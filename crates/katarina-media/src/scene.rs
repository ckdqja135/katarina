//! 클립 ▸ 장면 편집 감지…의 분석(FilmCraft `crates/render/src/scene.rs`와 `crates/engine/src/scene_detect.rs`,
//! MIT/Apache-2.0): 클립에서 장면이 바뀌는 곳(하드 컷)을 찾는다.
//!
//! 장마다 줄인 그림의 서명(32×18 격자의 평균 휘도와 채널마다 16칸 히스토그램)을 만들고, 이웃한 두 장의 차이를
//! 히스토그램 거리(정규화한 히스토그램의 L1 거리의 절반, 0…1)와 격자 휘도 차이의 평균(0…1)을 섞어 잰다. 하드 컷은
//! 둘 다 바꾸고, 카메라·피사체의 움직임은 격자만, 조명 변화는 여러 장에 걸쳐 히스토그램을 천천히 옮긴다.
//!
//! 장 *i*는 그 차이가 감도가 정하는 문턱을 넘고 **둘레의 움직임(앞뒤 차이의 중앙값)보다 뚜렷이 크면** 새 장면의
//! 첫 장이다. 바쁜 화면은 더 큰 변화가 있어야 한다. 최소 장면 길이보다 짧은 장면(번쩍임, 한 장짜리 오류)은 앞
//! 장면에 합친다.
//!
//! 그림은 클립을 분석하는 효과와 같은 길로 읽는다([`crate::analysis`]): 효과·모션 없이, 클립 시간의 시퀀스 프레임
//! 격자를 가로 256픽셀 이하로. 읽는 동안 상태 표시줄의 클립 분석 진행에 보인다.

use katarina_core::{Clip, RenderPlan};

use crate::FfmpegTools;
use crate::analysis::{Stop, analysis_size, read_frames};

/// 서명의 격자 크기와 히스토그램 칸 수.
const GW: usize = 32;
const GH: usize = 18;
const BINS: usize = 16;
/// 읽는 그림의 가로 픽셀(빠르게. 두 척도에 자세한 그림은 필요 없다).
const ANALYSIS_WIDTH: f64 = 256.0;

/// 한 장의 줄인 그림.
#[derive(Clone, Debug, PartialEq)]
struct Signature {
    grid: Vec<f32>,
    hist: [f32; 3 * BINS],
}

/// RGBA8 그림(`w`×`h`, 줄 순서, 픽셀마다 4바이트)의 서명.
fn signature(rgba: &[u8], w: usize, h: usize) -> Signature {
    let mut grid = vec![0f32; GW * GH];
    let mut count = vec![0u32; GW * GH];
    let mut hist = [0f32; 3 * BINS];
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Signature { grid, hist };
    }
    // 많아야 256×144 픽셀쯤만 본다.
    let step_x = (w / 256).max(1);
    let step_y = (h / 144).max(1);
    let mut n = 0u32;
    for y in (0..h).step_by(step_y) {
        let gy = y * GH / h;
        for x in (0..w).step_by(step_x) {
            let i = (y * w + x) * 4;
            let (r, g, b) = (f32::from(rgba[i]), f32::from(rgba[i + 1]), f32::from(rgba[i + 2]));
            let gi = gy * GW + x * GW / w;
            grid[gi] += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count[gi] += 1;
            hist[usize::from(rgba[i]) * BINS / 256] += 1.0;
            hist[BINS + usize::from(rgba[i + 1]) * BINS / 256] += 1.0;
            hist[2 * BINS + usize::from(rgba[i + 2]) * BINS / 256] += 1.0;
            n += 1;
        }
    }
    for (g, c) in grid.iter_mut().zip(&count) {
        *g = if *c > 0 { *g / *c as f32 / 255.0 } else { 0.0 };
    }
    let inv = 1.0 / n.max(1) as f32;
    hist.iter_mut().for_each(|v| *v *= inv);
    Signature { grid, hist }
}

/// 두 장이 다른 정도(0 = 같다 … 1).
fn difference(a: &Signature, b: &Signature) -> f32 {
    // 채널마다 두 분포의 L1 거리의 절반은 0…1이다.
    let h: f32 = a.hist.iter().zip(&b.hist).map(|(x, y)| (x - y).abs()).sum::<f32>() / 6.0;
    let g: f32 = a.grid.iter().zip(&b.grid).map(|(x, y)| (x - y).abs()).sum::<f32>() / (GW * GH) as f32;
    // 격자 차이는 서로 다른 장면 사이에서도 0.5를 잘 넘지 않는다: 두 배로 친다.
    (0.5 * h + 0.5 * (2.0 * g).min(1.0)).clamp(0.0, 1.0)
}

/// 감지 설정.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneOptions {
    /// 0(가장 뚜렷한 컷만) … 100(희미한 컷도). 기본 50.
    pub sensitivity: f32,
    /// 남길 가장 짧은 장면(프레임). 앞 컷에서 이보다 가까운 컷은 버린다.
    pub min_shot_frames: usize,
}

impl Default for SceneOptions {
    fn default() -> Self {
        SceneOptions {
            sensitivity: 50.0,
            min_shot_frames: 6,
        }
    }
}

impl SceneOptions {
    /// 컷이 넘어야 하는 차이.
    fn threshold(&self) -> f32 {
        let s = self.sensitivity.clamp(0.0, 100.0) / 100.0;
        0.45 - 0.33 * s
    }
}

/// 새 장면이 시작하는 장들. `diffs[i]`는 장 `i - 1`과 장 `i`의 차이다(`diffs[0]`은 보지 않는다).
fn detect_cuts(diffs: &[f32], opt: &SceneOptions) -> Vec<usize> {
    const WINDOW: usize = 5;
    let thr = opt.threshold();
    let mut cuts: Vec<usize> = Vec::new();
    for i in 1..diffs.len() {
        let d = diffs[i];
        if d < thr {
            continue;
        }
        // 둘레의 움직임: 이웃(자기 빼고)의 중앙값.
        let lo = i.saturating_sub(WINDOW).max(1);
        let hi = (i + WINDOW + 1).min(diffs.len());
        let mut around: Vec<f32> = (lo..hi).filter(|&j| j != i).map(|j| diffs[j]).collect();
        let med = if around.is_empty() {
            0.0
        } else {
            around.sort_by(f32::total_cmp);
            around[around.len() / 2]
        };
        if d < 2.5 * med + 0.05 {
            continue;
        }
        // 극대만(두 장짜리 디졸브는 큰 쪽 한 번).
        if diffs.get(i + 1).is_some_and(|n| *n > d) || (i > 1 && diffs[i - 1] > d && cuts.last() != Some(&(i - 1))) {
            continue;
        }
        let since = cuts.last().copied().unwrap_or(0);
        if i - since < opt.min_shot_frames.max(1) {
            continue;
        }
        cuts.push(i);
    }
    cuts
}

/// 장을 차례로 넣고 끝에 컷을 읽는 감지기.
#[derive(Clone, Debug, Default)]
struct SceneDetector {
    prev: Option<Signature>,
    diffs: Vec<f32>,
}

impl SceneDetector {
    fn push_rgba(&mut self, rgba: &[u8], w: usize, h: usize) {
        let sig = signature(rgba, w, h);
        let d = self.prev.as_ref().map_or(0.0, |p| difference(p, &sig));
        self.diffs.push(d);
        self.prev = Some(sig);
    }

    fn cuts(&self, opt: &SceneOptions) -> Vec<usize> {
        detect_cuts(&self.diffs, opt)
    }
}

/// 장면 편집 감지가 끝나지 못한 까닭.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// `stop`이 참이 되었다.
    Stopped,
    /// 클립을 끝까지 읽지 못했다.
    Read(String),
}

/// 계획 `plan`(그 클립이 놓인 시퀀스의 계획)의 클립 `clip`에서 새 장면이 시작하는 장들(클립 첫 장부터 센 번호,
/// 1 이상). `stop`이 참이 되면 그만둔다.
pub fn detect(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    clip: &Clip,
    options: SceneOptions,
    stop: Stop<'_>,
) -> Result<Vec<i64>, SceneError> {
    let rate = plan.output.frame_rate;
    let video = plan
        .asset(clip.source(rate))
        .and_then(|a| a.info.video.as_ref())
        .ok_or_else(|| SceneError::Read("the clip has no picture".into()))?;
    let size = analysis_size((video.width, video.height), ANALYSIS_WIDTH);
    let frames = read_frames(tools, plan, clip, size, stop).map_err(SceneError::Read)?;
    let mut detector = SceneDetector::default();
    let mut read = 0;
    for frame in frames {
        detector.push_rgba(&frame, size.0 as usize, size.1 as usize);
        read += 1;
    }
    if stop() {
        return Err(SceneError::Stopped);
    }
    if read < clip.frames {
        return Err(SceneError::Read(format!("read {read} of {} frames", clip.frames)));
    }
    Ok(detector.cuts(&options).into_iter().map(|i| i as i64).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 합성한 장면 한 장: `shot`이 고르는 무늬가 시간 `t`에 따라 움직인다(이동과 잡음).
    fn frame(shot: u32, t: u32, w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        let mut seed = shot.wrapping_mul(2_654_435_761) ^ t.wrapping_mul(40_503);
        for y in 0..h {
            for x in 0..w {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let noise = ((seed >> 16) % 9) as i32 - 4;
                let xx = (x as u32 + 2 * t) as f32;
                let (r, g, b) = match shot % 4 {
                    0 => (40.0 + 150.0 * (xx * 0.05).sin().abs(), 90.0, 160.0),
                    1 => (200.0, 180.0 - (y as f32) * 0.5, 40.0 + (xx * 0.1).cos().abs() * 60.0),
                    2 => (
                        if (xx as usize / 8 + y / 8).is_multiple_of(2) {
                            230.0
                        } else {
                            20.0
                        },
                        120.0,
                        60.0,
                    ),
                    _ => (
                        30.0,
                        30.0 + (y as f32 * 1.5).min(200.0),
                        30.0 + (xx * 0.03).sin().abs() * 200.0,
                    ),
                };
                let i = (y * w + x) * 4;
                v[i] = (r as i32 + noise).clamp(0, 255) as u8;
                v[i + 1] = (g as i32 + noise).clamp(0, 255) as u8;
                v[i + 2] = (b as i32 + noise).clamp(0, 255) as u8;
                v[i + 3] = 255;
            }
        }
        v
    }

    fn run(shots: &[(u32, u32)], opt: &SceneOptions) -> Vec<usize> {
        let mut d = SceneDetector::default();
        let mut t = 0;
        for &(shot, len) in shots {
            for _ in 0..len {
                d.push_rgba(&frame(shot, t, 96, 54), 96, 54);
                t += 1;
            }
        }
        d.cuts(opt)
    }

    #[test]
    fn finds_hard_cuts_ignores_motion_and_merges_flashes() {
        let cuts = run(&[(0, 20), (1, 15), (2, 25), (3, 12), (0, 10)], &SceneOptions::default());
        assert_eq!(cuts, vec![20, 35, 60, 72]);
        // 움직이는 한 장면: 어느 감도에서도 컷이 없다.
        for s in [0.0, 50.0, 100.0] {
            let opt = SceneOptions {
                sensitivity: s,
                ..SceneOptions::default()
            };
            assert!(run(&[(2, 60)], &opt).is_empty(), "sensitivity {s}");
        }
        // 두 장짜리 번쩍임: 들어가는 컷만 남고, 두 장 뒤에 나오는 컷은 최소 장면 길이보다 가깝다.
        assert_eq!(run(&[(0, 20), (1, 2), (0, 20)], &SceneOptions::default()), vec![20]);
    }
}
