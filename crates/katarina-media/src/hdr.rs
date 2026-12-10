//! HDR(HLG·PQ) 원본을 SDR(BT.709) 시퀀스에 넣을 때의 변환.
//!
//! FilmCraft의 기본값(Auto Tone Map Media)과 같은 방식이다(`filmcraft-color`의
//! `transform.rs`, MIT/Apache-2.0). 공식은 ITU-R BT.2100, BT.2390, BT.2408을 따른다.
//!
//! - **HLG**: 역 OETF로 장면 빛을 구하고, SDR 디스플레이(100cd/m²)의 시스템 감마(약 0.846)로
//!   BT.2100 OOTF를 다시 적용한다. HLG 100%는 SDR 흰색, 75%(기준 흰색)는 선형 약 0.33이 된다.
//!   휴대폰과 Apple의 SDR 변환과 같은 결과다.
//! - **PQ**: 기준 흰색(203cd/m²)을 1로 두고, max(R,G,B)에 BT.2390 EETF를 적용해 원본 최대
//!   밝기를 SDR 흰색으로 줄인다. 비율로 곱해 색조와 채도를 지킨다.
//!
//! 시퀀스 ▸ 시퀀스 설정의 색상 관리(FilmCraft `InputTransform`과 같다):
//!
//! - **미디어 자동 톤 매핑을 끄면**([`Hdr::Unmapped`]) HLG는 기준 디스플레이(1000cd/m², 시스템 감마 1.2)의 빛,
//!   PQ는 밝기 그대로(기준 흰색 = SDR 흰색), 로그는 곡선만 풀어 SDR 흰색을 넘는 밝기를 자른다.
//! - **HLG를 BT.2446-1 A로**([`Hdr::HlgBt2446`]) 바꾸면 기준 디스플레이의 빛에 ITU-R BT.2446-1 방법 A를
//!   적용한다(방송용, 색차 보정 포함).
//!
//! 모든 경우 BT.2020 → BT.709 행렬을 거친 뒤 음수 성분이 있으면 휘도 쪽으로 채도를 줄여
//! 색역 안에 넣고, sRGB 곡선으로 부호화한다(FilmCraft의 SDR 곡선).
//!
//! 이 변환을 3D LUT(`.cube`)로 만들어 FFmpeg의 `lut3d` 필터로 적용한다. LUT 파일은 임시 폴더에
//! 한 번 만들어 두고, FFmpeg를 그 폴더에서 실행해 파일 이름만으로 가리킨다(경로를 필터 문자열에
//! 넣을 때의 이스케이프를 피한다).

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use katarina_core::{ColorSpace, Hdr, MediaAsset, RenderPlan};

/// BT.2408 HDR 기준 흰색(cd/m²).
pub(crate) const REFERENCE_WHITE_NITS: f64 = 203.0;
/// HLG를 바꿔 보여 줄 SDR 디스플레이의 최대 밝기(cd/m²).
const SDR_PEAK_NITS: f64 = 100.0;
/// HLG 기준 디스플레이의 최대 밝기(cd/m², BT.2100).
const HDR_PEAK_NITS: f64 = 1000.0;
pub use katarina_core::DEFAULT_PQ_PEAK_NITS;
/// LUT 한 변의 격자 수.
pub const LUT_SIZE: usize = 33;
/// LUT의 계산 방식이 바뀌면 올린다(파일 이름에 들어간다).
const LUT_VERSION: u32 = 1;

const BT2020_LUMA: [f64; 3] = [0.2627, 0.6780, 0.0593];
const BT709_LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];
/// 선형 BT.2020 RGB → 선형 BT.709 RGB(ITU-R BT.2087의 역, 각 행의 합은 1).
const BT2020_TO_BT709: [[f64; 3]; 3] = [
    [1.660_491_002_1, -0.587_641_138_8, -0.072_849_863_3],
    [-0.124_550_474_5, 1.132_899_897_1, -0.008_349_422_6],
    [-0.018_150_763_4, -0.100_578_898_0, 1.118_729_661_4],
];

/// PQ 신호(0~1) → 밝기(cd/m²). SMPTE ST 2084 EOTF.
pub fn pq_nits(signal: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
    let p = signal.clamp(0.0, 1.0).powf(1.0 / m2);
    10_000.0 * ((p - c1).max(0.0) / (c2 - c3 * p)).powf(1.0 / m1)
}

/// 밝기(cd/m²) → PQ 신호(0~1). SMPTE ST 2084 역 EOTF.
pub fn pq_signal(nits: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
    let y = (nits / 10_000.0).clamp(0.0, 1.0).powf(m1);
    ((c1 + c2 * y) / (1.0 + c3 * y)).powf(m2)
}

/// HLG 신호(0~1) → 장면 빛(0~1). ARIB STD-B67 역 OETF.
fn hlg_scene(signal: f64) -> f64 {
    let (a, b): (f64, f64) = (0.178_832_77, 0.284_668_92);
    let c = 0.5 - a * (4.0 * a).ln();
    let e = signal.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - c) / a).exp() + b) / 12.0
    }
}

/// 최대 밝기 `nits`인 디스플레이의 HLG 시스템 감마(BT.2100 확장식).
fn hlg_system_gamma(nits: f64) -> f64 {
    1.2 * 1.111f64.powf((nits / 1000.0).log2())
}

/// ITU-R BT.2390 EETF: 최대 밝기 `src_peak`의 밝기 `nits`를 최대 `dst_peak`로 옮긴다.
fn bt2390_eetf(nits: f64, src_peak: f64, dst_peak: f64) -> f64 {
    if dst_peak >= src_peak || nits <= 0.0 {
        return nits.max(0.0).min(src_peak.max(dst_peak));
    }
    let smax = pq_signal(src_peak);
    let e1 = (pq_signal(nits) / smax).min(1.0);
    let max_lum = pq_signal(dst_peak) / smax;
    let ks = 1.5 * max_lum - 0.5;
    let e2 = if e1 < ks {
        e1
    } else {
        let t = (e1 - ks) / (1.0 - ks);
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks) + (-2.0 * t3 + 3.0 * t2) * max_lum
    };
    pq_nits(e2 * smax)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 음수 성분이 있으면 휘도 쪽으로 채도를 딱 그만큼 줄인다. 색역 안의 색은 그대로다.
pub(crate) fn desaturate_into_gamut(c: [f64; 3]) -> [f64; 3] {
    let min = c[0].min(c[1]).min(c[2]);
    if min >= 0.0 {
        return c;
    }
    let y = dot(BT709_LUMA, c);
    if y <= 0.0 {
        return [0.0; 3];
    }
    let t = y / (y - min);
    c.map(|v| (y + (v - y) * t).max(0.0))
}

fn srgb_encode(linear: f64) -> f64 {
    if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

/// BT.2020 HDR 신호(R'G'B', 0~1) → 선형 SDR BT.709 RGB(1 = SDR 흰색, 1을 넘을 수 있다).
pub fn to_sdr_linear(hdr: Hdr, signal: [f64; 3]) -> [f64; 3] {
    let mut c = match hdr {
        Hdr::Space(space) => return crate::color_space::to_sdr_linear(space, signal, true),
        Hdr::Unmapped(ColorSpace::Rec2100Hlg) => hlg_reference_display(signal),
        Hdr::Unmapped(ColorSpace::Rec2100Pq) => signal.map(|e| pq_nits(e) / REFERENCE_WHITE_NITS),
        Hdr::Unmapped(space) => return crate::color_space::to_sdr_linear(space, signal, false),
        Hdr::HlgBt2446 => bt2446a(hlg_reference_display(signal)),
        Hdr::Hlg => {
            let scene = signal.map(hlg_scene);
            let ys = dot(BT2020_LUMA, scene).max(0.0);
            // SDR 감마는 1보다 작아 지수가 음수다. 휘도 0은 무한대가 아니라 검정이다.
            let gain = if ys > 0.0 {
                ys.powf(hlg_system_gamma(SDR_PEAK_NITS) - 1.0)
            } else {
                0.0
            };
            scene.map(|v| v * gain)
        }
        Hdr::Pq { .. } => signal.map(|e| pq_nits(e) / REFERENCE_WHITE_NITS),
    };
    c = BT2020_TO_BT709.map(|row| dot(row, c));
    if let Hdr::Pq { peak_nits } = hdr {
        c = tone_map(c, f64::from(peak_nits).clamp(REFERENCE_WHITE_NITS, 10_000.0));
    }
    desaturate_into_gamut(c)
}

/// HLG 신호 → 기준 디스플레이(1000cd/m², 시스템 감마 1.2)의 빛(BT.2020, 1 = 기준 흰색 203cd/m²): HLG 75%가
/// 1이다.
fn hlg_reference_display(signal: [f64; 3]) -> [f64; 3] {
    let scene = signal.map(hlg_scene);
    let ys = dot(BT2020_LUMA, scene).max(0.0);
    let gain = if ys > 0.0 {
        HDR_PEAK_NITS / REFERENCE_WHITE_NITS * ys.powf(hlg_system_gamma(HDR_PEAK_NITS) - 1.0)
    } else {
        0.0
    };
    scene.map(|v| v * gain)
}

/// ITU-R BT.2446-1 §4.1 방법 A(1000 → 100cd/m²): 기준 디스플레이의 빛(BT.2020, 1 = 203cd/m²) → SDR 선형 빛
/// (BT.2020, 1 = SDR 흰색). 색차 보정까지 한다(FilmCraft `crates/color/src/transform.rs`의 `bt2446a`).
fn bt2446a(c: [f64; 3]) -> [f64; 3] {
    let rgb = c.map(|v| {
        (v * REFERENCE_WHITE_NITS / HDR_PEAK_NITS)
            .clamp(0.0, 1.0)
            .powf(1.0 / 2.4)
    });
    let y = dot(BT2020_LUMA, rgb);
    if y <= 0.0 {
        return [0.0; 3];
    }
    // ρ = 1 + 32·(최대 밝기 / 10000)^(1/2.4): HDR 1000cd/m², SDR 100cd/m².
    let rho = |peak: f64| 1.0 + 32.0 * (peak / 10_000.0).powf(1.0 / 2.4);
    let (rho_hdr, rho_sdr) = (rho(HDR_PEAK_NITS), rho(SDR_PEAK_NITS));
    let yp = (1.0 + (rho_hdr - 1.0) * y).ln() / rho_hdr.ln();
    let yc = if yp <= 0.7399 {
        1.0770 * yp
    } else if yp < 0.9909 {
        -1.1510 * yp * yp + 2.7811 * yp - 0.6302
    } else {
        0.5 * yp + 0.5
    };
    let sdr = (rho_sdr.powf(yc) - 1.0) / (rho_sdr - 1.0);
    let scale = sdr / (1.1 * y);
    let cb = scale * (rgb[2] - y) / 1.8814;
    let cr = scale * (rgb[0] - y) / 1.4746;
    let luma = sdr - (0.1 * cr).max(0.0);
    let r = luma + 1.4746 * cr;
    let b = luma + 1.8814 * cb;
    let g = (luma - BT2020_LUMA[0] * r - BT2020_LUMA[2] * b) / BT2020_LUMA[1];
    [r, g, b].map(|v| v.max(0.0).powf(2.4))
}

/// 선형 빛(1 = 기준 흰색 203cd/m²)의 max(R,G,B)에 BT.2390 EETF를 적용해 최대 밝기 `peak`(cd/m²)를 SDR 흰색으로
/// 줄인다. 비율로 곱해 색조와 채도를 지킨다.
pub(crate) fn tone_map(c: [f64; 3], peak: f64) -> [f64; 3] {
    let m = c[0].max(c[1]).max(c[2]);
    if m <= 0.0 {
        return c;
    }
    let nits = m * REFERENCE_WHITE_NITS;
    let k = if nits >= peak {
        1.0 / m
    } else {
        bt2390_eetf(nits, peak, REFERENCE_WHITE_NITS) / nits
    };
    c.map(|v| v * k)
}

/// BT.2020 HDR 신호(R'G'B', 0~1) → SDR BT.709 신호(R'G'B', 0~1).
pub fn to_sdr(hdr: Hdr, signal: [f64; 3]) -> [f64; 3] {
    to_sdr_linear(hdr, signal).map(|v| srgb_encode(v.clamp(0.0, 1.0)))
}

/// `hdr`의 LUT 파일 이름.
pub fn lut_name(hdr: Hdr) -> String {
    match hdr {
        Hdr::Hlg => format!("hlg-to-sdr-v{LUT_VERSION}.cube"),
        Hdr::Pq { peak_nits } => format!("pq{peak_nits}-to-sdr-v{LUT_VERSION}.cube"),
        Hdr::Space(space) => format!("{space:?}-to-sdr-v{LUT_VERSION}.cube"),
        Hdr::Unmapped(space) => format!("{space:?}-unmapped-to-sdr-v{LUT_VERSION}.cube"),
        Hdr::HlgBt2446 => format!("hlg-bt2446-to-sdr-v{LUT_VERSION}.cube"),
    }
}

/// `hdr`의 변환을 담은 `.cube` 3D LUT(빨강이 가장 빨리 바뀐다).
pub fn cube(hdr: Hdr) -> String {
    let n = LUT_SIZE;
    let mut text = format!("TITLE \"Katarina {hdr:?} to SDR\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
    let step = |i: usize| i as f64 / (n - 1) as f64;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let [r, g, b] = lut_value(hdr, [step(r), step(g), step(b)]);
                let _ = writeln!(text, "{r:.6} {g:.6} {b:.6}");
            }
        }
    }
    text
}

/// LUT 한 칸의 값. 톤 매핑을 끈 변환은 SDR 흰색 위를 자르지 않고 sRGB 곡선을 이어 적는다(FFmpeg가 보간한 뒤
/// 자른다): 잘리는 곳이 격자 사이에 있으면 보간이 흰색을 낮추기 때문이다(PQ 203nit가 255가 아니라 245).
fn lut_value(hdr: Hdr, signal: [f64; 3]) -> [f64; 3] {
    match hdr {
        Hdr::Unmapped(_) => to_sdr_linear(hdr, signal).map(|v| srgb_encode(v.max(0.0))),
        _ => to_sdr(hdr, signal),
    }
}

/// LUT 파일을 두는 폴더.
pub(crate) fn lut_dir() -> PathBuf {
    std::env::temp_dir().join("katarina-luts")
}

/// 색 보정 LUT 파일 이름의 앞.
pub(crate) const GRADE_PREFIX: &str = "grade-";
/// 다른 효과가 구워 두는 파일(키·ProcAmp의 LUT, 리버브의 임펄스 응답) 이름의 앞.
pub(crate) const FX_PREFIX: &str = "fx-";
/// 그래픽 클립 그림 파일 이름의 앞([`katarina_core::Graphic::file_name`]).
const GRAPHIC_PREFIX: &str = "graphic-";
/// 이만큼 쓰이지 않은 색 보정 LUT·효과 파일은 지운다(값을 끌 때마다 새 파일이 생긴다).
pub(crate) const GRADE_KEEP: Duration = Duration::from_secs(60);
/// 살아 있는 [`FileHold`]의 수.
static HOLDS: AtomicUsize = AtomicUsize::new(0);

/// 살아 있는 동안 LUT 폴더의 오래된 파일을 지우지 않는다. 움직이는 마스크·그래픽의 그림은 FFmpeg가 프레임마다
/// 여므로, 미리 다 그려 둔 뒤 그리기나 내보내기가 오래 걸려도 다 읽기 전에 지워지면 안 된다.
#[must_use]
pub struct FileHold(());

/// [`FileHold`]를 만든다. 내보내기는 작업이 끝날 때까지, 그림 시퀀스를 그리는 쪽은 다 그릴 때까지 쥔다.
pub fn hold_files() -> FileHold {
    HOLDS.fetch_add(1, Ordering::AcqRel);
    FileHold(())
}

impl Drop for FileHold {
    fn drop(&mut self) {
        HOLDS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// LUT 폴더에 `name` 파일이 없으면 `text`로 만든다(다른 스레드·프로세스와 겹쳐도 완성된 파일만 보이도록 임시
/// 이름으로 쓴 뒤 바꾼다). 이미 있으면 쓰인 시각만 새로 한다.
pub(crate) fn write_lut<T: AsRef<[u8]>>(name: &str, text: impl FnOnce() -> T) -> io::Result<()> {
    static TEMP: AtomicU64 = AtomicU64::new(0);
    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    let folder = lut_dir();
    let path = folder.join(name);
    if path.is_file() {
        let _ = fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
        return Ok(());
    }
    fs::create_dir_all(&folder)?;
    let temp = folder.join(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temp, text())?;
    fs::rename(&temp, &path)?;
    if WRITTEN.fetch_add(1, Ordering::Relaxed).is_multiple_of(16) {
        prune_grades(&folder);
    }
    Ok(())
}

/// 한동안 쓰이지 않은 색 보정 LUT·효과 파일·그래픽 그림·마스크 그림을 지운다(지운 것이 다시 필요하면 [`write_lut`]가
/// 다시 만든다).
fn prune_grades(folder: &std::path::Path) {
    if HOLDS.load(Ordering::Acquire) > 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > GRADE_KEEP));
        let name = entry.file_name().to_string_lossy().into_owned();
        if old
            && [GRADE_PREFIX, GRAPHIC_PREFIX, FX_PREFIX, crate::mask::PREFIX]
                .iter()
                .any(|p| name.starts_with(p))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 계획을 그리는 FFmpeg를 실행할 폴더: HDR 원본의 변환 LUT, 효과가 구운 파일([`crate::fx`]가 쓴다), 그래픽 클립의
/// 그림, 컬러 바·리더 그림, 마스크 그림, 혼합 모드의 큐브·무늬가 있는 곳. 그런 것이 없으면 `None`. 그래픽 클립의 그림은 여기서
/// 그린다(움직이는 그래픽은 읽을 때 필요한 프레임만 그린다). 마스크 그림과 혼합 모드의 파일은 그림의 크기를 아는
/// 필터 그래프가 만들 때 쓴다.
pub fn prepare_plan(plan: &RenderPlan) -> io::Result<Option<PathBuf>> {
    fn graphics(plan: &RenderPlan) -> io::Result<bool> {
        let mut any = false;
        for (_, graphic) in &plan.graphics {
            if !graphic.animated() {
                write_lut(&graphic.file_name(), || crate::graphic::qoi_file(graphic))?;
            }
            any = true;
        }
        for (_, inner) in &plan.nests {
            any |= graphics(inner)?;
        }
        Ok(any)
    }
    fn grades(plan: &RenderPlan) -> bool {
        let here = plan
            .looks
            .iter()
            .flatten()
            .any(|f| f.enabled && (crate::fx::bakes_files(f.kind) || f.has_keys()));
        here || plan.nests.iter().any(|(_, inner)| grades(inner))
    }
    fn layers(plan: &RenderPlan) -> bool {
        let here = plan
            .stacks
            .iter()
            .any(|s| !s.masks.is_empty() || s.layers.iter().any(|l| l.mix.is_none() && !l.effects.blend.is_normal()));
        here || plan.nests.iter().any(|(_, inner)| layers(inner))
    }
    // 컬러 바와 리더의 그림은 그래프가 읽을 때 그린다.
    fn pictures(plan: &RenderPlan) -> bool {
        use katarina_core::Synthetic;
        let here = plan.assets.iter().any(|a| {
            matches!(
                a.info.synthetic,
                Some(Synthetic::BarsAndTone | Synthetic::CountingLeader)
            )
        });
        here || plan.nests.iter().any(|(_, inner)| pictures(inner))
    }
    let drawn = graphics(plan)? | pictures(plan);
    let dir = prepare(plan.media())?;
    if dir.is_none() && (drawn || grades(plan) || layers(plan)) {
        fs::create_dir_all(lut_dir())?;
        return Ok(Some(lut_dir()));
    }
    Ok(dir)
}

/// 층마다(마스크들, 그릴 그림) 정지 마스크(키프레임이 없는 것)의 그림을 LUT 폴더에 써 둔다. 필터 그래프가 마스크가
/// 있는 층을 그릴 때 부른다(움직이는 마스크는 읽을 때 필요한 프레임만 그린다). 층이 하나라도 있으면 `true`.
pub fn prepare_masks<'a>(
    layers: impl IntoIterator<Item = (&'a [katarina_core::mask::Mask], crate::mask::Raster)>,
) -> io::Result<bool> {
    let mut any = false;
    for (masks, raster) in layers {
        if !masks.iter().any(katarina_core::mask::Mask::is_animated) {
            crate::mask::write_still(masks, &raster)?;
        }
        any = true;
    }
    Ok(any)
}

/// `assets` 가운데 HDR 원본이 쓸 LUT 파일을 만들어 두고, FFmpeg를 실행할 폴더를 돌려준다.
/// HDR 원본이 없으면 `None`.
pub fn prepare<'a>(assets: impl IntoIterator<Item = &'a MediaAsset>) -> io::Result<Option<PathBuf>> {
    static TEMP: AtomicU64 = AtomicU64::new(0);
    let mut dir = None;
    for hdr in assets.into_iter().filter_map(|a| a.info.video.as_ref()?.hdr) {
        let folder = dir.get_or_insert_with(lut_dir);
        let path = folder.join(lut_name(hdr));
        if path.is_file() {
            continue;
        }
        fs::create_dir_all(&*folder)?;
        // 다른 스레드·프로세스와 겹쳐도 완성된 파일만 보이도록 임시 이름으로 쓴 뒤 바꾼다.
        let temp = folder.join(format!(
            "{}.{}.{}.tmp",
            lut_name(hdr),
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&temp, cube(hdr))?;
        fs::rename(&temp, &path)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PQ: Hdr = Hdr::Pq { peak_nits: 1000 };

    #[test]
    fn held_folders_keep_their_old_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let frame = dir.path().join(format!("{}000123.qoi", crate::mask::PREFIX));
        fs::write(&frame, b"").unwrap();
        let old = SystemTime::now() - GRADE_KEEP * 2;
        fs::File::options()
            .write(true)
            .open(&frame)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let hold = hold_files();
        prune_grades(dir.path());
        assert!(frame.is_file(), "an export may still read it");
        drop(hold);
    }

    fn gray(hdr: Hdr, signal: f64) -> f64 {
        let [r, g, b] = to_sdr_linear(hdr, [signal; 3]);
        assert!((r - g).abs() < 1e-9 && (g - b).abs() < 1e-9, "grey stays grey");
        r
    }

    #[test]
    fn bt2446a_matches_filmcraft_and_the_unmapped_conversions_clip() {
        // FilmCraft `transform.rs`의 BT.2446-1 A 표(BT.2020, 행렬 전).
        for (input, want) in [
            ([0.18; 3], [0.096_809_55; 3]),
            ([1.0; 3], [0.405_953_44; 3]),
            ([0.7, 0.2, 0.05], [0.312_827_63, 0.096_134_81, 0.027_484_13]),
        ] {
            let got = bt2446a(input);
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-5, "{input:?}: {got:?}");
            }
        }
        // HLG 75%(기준 흰색)는 기준 디스플레이에서 1이다. BT.2446은 그것을 SDR 흰색 아래로 둔다.
        assert!((gray(Hdr::Unmapped(ColorSpace::Rec2100Hlg), 0.75) - 1.0).abs() < 0.002);
        assert!((gray(Hdr::HlgBt2446, 0.75) - 0.406).abs() < 0.002);
        // 톤 매핑을 끄면 SDR 흰색 위가 잘린다: 400nit는 흰색, 톤 매핑하면 흰색보다 어둡다.
        let unmapped = to_sdr(Hdr::Unmapped(ColorSpace::Rec2100Pq), [pq_signal(400.0); 3])[0];
        assert!((unmapped - 1.0).abs() < 1e-9);
        assert!(to_sdr(PQ, [pq_signal(400.0); 3])[0] < 0.99);
        assert!((gray(Hdr::Unmapped(ColorSpace::Rec2100Pq), pq_signal(203.0)) - 1.0).abs() < 0.001);
        // 로그도 밝은 부분을 줄이지 않는다.
        let slog = Hdr::Space(ColorSpace::SLog3SGamut3Cine);
        let bright = 0.8;
        assert!(gray(Hdr::Unmapped(ColorSpace::SLog3SGamut3Cine), bright) > 1.5);
        assert!(gray(slog, bright) <= 1.0 + 1e-9);
        assert_ne!(lut_name(Hdr::Hlg), lut_name(Hdr::HlgBt2446));
        assert_ne!(lut_name(slog), lut_name(Hdr::Unmapped(ColorSpace::SLog3SGamut3Cine)));
    }

    #[test]
    fn transfer_curves_match_their_reference_points() {
        // BT.2408: PQ 100 / 203 / 1000 cd/m² = 0.508 / 0.581 / 0.752.
        for (nits, signal) in [(100.0, 0.508), (203.0, 0.581), (1000.0, 0.752)] {
            assert!((pq_signal(nits) - signal).abs() < 0.001, "{nits}");
            assert!((pq_nits(pq_signal(nits)) - nits).abs() < 1e-6 * nits);
        }
        assert!((hlg_scene(1.0) - 1.0).abs() < 1e-4);
        assert!((hlg_scene(0.5) - 1.0 / 12.0).abs() < 1e-12);
        assert!((hlg_system_gamma(1000.0) - 1.2).abs() < 1e-12);
        assert!((hlg_system_gamma(100.0) - 0.846).abs() < 0.001);
    }

    #[test]
    fn reference_white_lands_where_filmcraft_puts_it() {
        // HLG 100%는 SDR 흰색, 75%(기준 흰색)는 선형 약 0.33.
        assert!((gray(Hdr::Hlg, 1.0) - 1.0).abs() < 0.001);
        assert!((gray(Hdr::Hlg, 0.75) - 0.33).abs() < 0.01, "{}", gray(Hdr::Hlg, 0.75));
        // PQ 기준 흰색(203cd/m²)은 선형 약 0.79, 원본 최대 밝기는 SDR 흰색.
        assert!(
            (gray(PQ, pq_signal(203.0)) - 0.79).abs() < 0.01,
            "{}",
            gray(PQ, pq_signal(203.0))
        );
        assert!((gray(PQ, pq_signal(1000.0)) - 1.0).abs() < 0.001);
        assert!(
            (gray(PQ, pq_signal(4000.0)) - 1.0).abs() < 1e-9,
            "above the peak clips to white"
        );
        // 어두운 곳은 그대로 둔다(무릎 아래).
        assert!((gray(PQ, pq_signal(20.0)) - 20.0 / 203.0).abs() < 1e-6);
        // 최대 밝기가 높을수록 같은 밝기가 더 어두워진다(손으로 푼 값 약 0.96).
        let brighter_master = gray(Hdr::Pq { peak_nits: 4000 }, pq_signal(1000.0));
        assert!((brighter_master - 0.96).abs() < 0.01, "{brighter_master}");
        for hdr in [Hdr::Hlg, PQ] {
            assert_eq!(to_sdr(hdr, [0.0; 3]), [0.0; 3]);
        }
    }

    #[test]
    fn grey_ramps_rise_and_wide_colours_fit_bt709() {
        for hdr in [Hdr::Hlg, PQ] {
            let ramp: Vec<f64> = (0..=1000).map(|i| to_sdr(hdr, [f64::from(i) / 1000.0; 3])[0]).collect();
            let falls: Vec<(usize, f64, f64)> = ramp
                .windows(2)
                .enumerate()
                .filter(|(_, w)| w[1] < w[0] - 1e-12)
                .map(|(i, w)| (i, w[0], w[1]))
                .collect();
            assert!(falls.is_empty(), "{hdr:?} falls at {falls:?}");
            for corner in [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
                [1.0, 0.2, 0.9],
            ] {
                let out = to_sdr(hdr, corner);
                assert!(
                    out.iter().all(|v| (0.0..=1.0).contains(v)),
                    "{hdr:?} {corner:?} → {out:?}"
                );
            }
        }
        // 색역 안의 색은 채도를 줄이지 않는다.
        assert_eq!(desaturate_into_gamut([0.2, 0.5, 0.1]), [0.2, 0.5, 0.1]);
        let fixed = desaturate_into_gamut([1.2, -0.1, 0.3]);
        assert!(fixed.iter().all(|v| *v >= 0.0));
        assert!(
            (dot(BT709_LUMA, fixed) - dot(BT709_LUMA, [1.2, -0.1, 0.3])).abs() < 1e-9,
            "luminance kept"
        );
    }

    #[test]
    fn the_cube_lists_every_grid_point_with_red_fastest() {
        let text = cube(Hdr::Hlg);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], "LUT_3D_SIZE 33");
        assert_eq!(lines.len(), 4 + 33 * 33 * 33);
        assert_eq!(lines[4], "0.000000 0.000000 0.000000");
        let rgb = |i: usize| -> Vec<f64> { lines[4 + i].split(' ').map(|v| v.parse().unwrap()).collect() };
        // 다음 줄은 빨강이 한 칸, 33줄 뒤는 초록이 한 칸 올라간 점이다.
        let (red, green) = (rgb(1), rgb(33));
        assert!(red[0] > red[1] && red[0] > red[2], "{red:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "{green:?}");
        assert_eq!(lines.last(), Some(&"1.000000 1.000000 1.000000"));
        assert_eq!(lut_name(PQ), "pq1000-to-sdr-v1.cube");
    }
}
