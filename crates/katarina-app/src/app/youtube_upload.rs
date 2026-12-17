//! 파일 ▸ 내보내기 ▸ 유튜브 ▸ 현재 작업 영상 내보내기…: 지금 시퀀스를 유튜브에 맞는 H.264로 내보낸 뒤 YouTube Data
//! API로 올린다([`crate::youtube`]). 외부 영상 파일 내보내기…는 고른 영상 파일을 그대로 올린다.
//!
//! - 창: Google 계정 로그인(기본 브라우저), OAuth 클라이언트(사용자 것이나 빌드에 넣은 것), 제목·설명·태그·
//!   카테고리·공개 범위(처음은 비공개)·시청자층(꼭 골라야 한다). 올리는 동안 창을 닫아도 상태 표시줄에 진행과 취소
//!   단추가 남는다. 다 올리면 창에 영상 주소를 보인다.
//! - 내보내기: 시퀀스가 1920×1080·3840×2160이면 YouTube 사전 설정, 아니면 소스와 일치(높은 비트 전송률)로 내보낸다.
//!   범위는 빠른 내보내기처럼 시작·끝 표시를 따른다. 파일은 이 사용자만 읽는 임시 폴더에 두고 끝나면 지운다.
//! - [`KatarinaApp::upload_file_to_youtube`]: 이미 만든 파일을 정보를 미리 채운 같은 창으로 올린다(내보내기 없이).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, RichText};
use katarina_export::{DEFAULT_PRESET, ExportJob, ExportStatus, find_preset};
use katarina_i18n::{t, t_dyn, tc, tf};

use super::export_page::{CaptionJob, ExportForm, ExportRange};
use super::{KatarinaApp, MessageKind};
use crate::theme;
use crate::youtube::oauth::{Granted, SIGN_IN_TIMEOUT, SignIn};
use crate::youtube::{
    self, Access, Auth, CATEGORIES, Client, DESCRIPTION_MAX, Privacy, Secret, TITLE_MAX, Uploaded, Video, YoutubeError,
    tags_from,
};

/// 유튜브 올리기의 상태.
#[derive(Default)]
pub(super) struct YoutubeState {
    dialog: Option<Draft>,
    /// 키체인에 갱신 토큰이 있는지. 창을 열 때 읽는다(매 프레임 키체인을 읽지 않는다).
    signed_in: bool,
    /// 메모리에만 두는 접근 토큰.
    access: Option<Access>,
    /// 키체인에 있는 사용자 클라이언트 보안 비밀번호의 끝 네 글자.
    secret_tail: Option<String>,
    signing_in: Option<SignInJob>,
    job: Option<Job>,
    /// 로그아웃하며 토큰을 취소하는 작업.
    revoking: Option<Worker>,
}

/// 창의 입력.
struct Draft {
    source: Source,
    video: Video,
    /// 쉼표로 나눈 태그.
    tags: String,
    client_id: String,
    /// 보안 비밀번호 입력란(저장하면 비운다).
    client_secret: String,
    /// 로그인·키체인 문제.
    error: Option<String>,
    /// 마지막으로 끝난 올리기: 영상 주소나 실패 문장.
    outcome: Option<Result<String, String>>,
}

/// 올릴 것.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    /// 지금 시퀀스를 내보내서.
    Sequence,
    /// 이미 만든 파일.
    File(PathBuf),
}

/// 작업 스레드 하나와 그 취소 깃발. 버리면 멈추고 끝날 때까지 기다린다.
struct Worker {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 브라우저에서 로그인을 기다리는 작업.
struct SignInJob {
    done: Receiver<Result<Granted, YoutubeError>>,
    /// 버리면 기다리기를 멈춘다.
    _worker: Worker,
}

/// 내보내고 올리는 작업.
struct Job {
    /// 창을 다시 열 때 보일 것.
    shown: (Source, Video),
    phase: Phase,
    /// 내보낸 파일이나 영문 이름으로 건 파일([`staged`])을 둔 임시 폴더. 작업을 버리면 지운다(내보내기나 올리기를
    /// 멈춘 뒤에).
    folder: Option<UploadFolder>,
}

enum Phase {
    /// 올릴 파일을 내보내는 중.
    Exporting(Box<Exporting>),
    Uploading {
        done: Receiver<(Result<Uploaded, YoutubeError>, Auth)>,
        /// 보낸 바이트와 전체.
        sent: Arc<[AtomicU64; 2]>,
        worker: Worker,
    },
}

/// 내보내기가 끝나면 `auth`로 `video`를 올린다.
struct Exporting {
    export: ExportJob,
    /// 번인 자막 그림 폴더(내보내는 동안 둔다).
    _captions: CaptionJob,
    video: Video,
    auth: Auth,
}

/// 올릴 파일을 내보내는 임시 폴더(이 사용자만 읽는다). 버리면 안의 파일까지 지운다.
struct UploadFolder(PathBuf);

impl UploadFolder {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("katarina-upload-{}-{n}", std::process::id()));
        #[cfg(unix)]
        let builder = {
            let mut builder = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
        };
        #[cfg(not(unix))]
        let builder = std::fs::DirBuilder::new();
        builder.create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for UploadFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 시퀀스 크기에 맞는 내장 사전 설정: 1920×1080·3840×2160이면 YouTube 사전 설정, 아니면 소스와 일치(시퀀스 크기와
/// 속도, 크기에 맞춘 비트 전송률). 세로나 다른 크기의 시퀀스를 늘이거나 띠를 두르지 않는다.
fn youtube_preset(width: u32, height: u32) -> &'static str {
    match (width, height) {
        (1920, 1080) => "YouTube 1080p Full HD",
        (3840, 2160) => "YouTube 2160p 4K Ultra HD",
        _ => DEFAULT_PRESET,
    }
}

/// 창에서 누른 것.
enum Click {
    SignIn,
    CancelSignIn,
    SignOut,
    SaveClient,
    ClearClient,
    Upload,
    Cancel,
}

impl KatarinaApp {
    /// 파일 ▸ 내보내기 ▸ 유튜브 ▸ 현재 작업 영상 내보내기…: 지금 시퀀스를 올리는 창을 연다. 올리는 중이면 그 진행을
    /// 보인다.
    pub(super) fn open_youtube_upload(&mut self) {
        let title = self
            .project
            .sequence()
            .map(|s| s.name.chars().take(TITLE_MAX).collect())
            .unwrap_or_default();
        self.upload_sequence_to_youtube(Video {
            title,
            ..Video::default()
        });
    }

    /// 지금 시퀀스를 올리는 창을 `video`로 미리 채워 연다. 내보내기는 창에서 "올리기"를 누를 때 한다.
    pub(super) fn upload_sequence_to_youtube(&mut self, video: Video) {
        self.open_youtube(Source::Sequence, video);
    }

    /// 파일 ▸ 내보내기 ▸ 유튜브 ▸ 외부 영상 파일 내보내기…: 영상 파일을 골라 올리는 창을 연다(제목은 파일 이름).
    /// 올리는 중이면 고르지 않고 그 진행을 보인다.
    pub(super) fn open_youtube_file_upload(&mut self) {
        if self.youtube.job.is_some() {
            return self.open_youtube(Source::Sequence, Video::default());
        }
        let Some(file) = (self.services.pick_video)() else {
            return;
        };
        let title = file
            .file_stem()
            .map(|s| s.to_string_lossy().chars().take(TITLE_MAX).collect())
            .unwrap_or_default();
        self.upload_file_to_youtube(
            file,
            Video {
                title,
                ..Video::default()
            },
        );
    }

    /// 이미 만든 영상 파일 `file`을 유튜브에 올리는 창을 연다(내보내기 없이). `video`는 창에 미리 채울 정보다.
    /// 시청자층(`made_for_kids`)은 사용자가 직접 고르도록 비워 두는 것이 좋다. 올리기는 사용자가 창에서 로그인하고
    /// "올리기"를 눌러야 시작한다. 다른 올리기가 진행 중이면 그 진행을 보인다.
    pub fn upload_file_to_youtube(&mut self, file: PathBuf, video: Video) {
        self.open_youtube(Source::File(file), video);
    }

    fn open_youtube(&mut self, source: Source, video: Video) {
        // 올리는 중이면 그 올리기를 보인다.
        let (source, video) = match &self.youtube.job {
            Some(_) if self.youtube.dialog.is_some() => return,
            Some(job) => job.shown.clone(),
            None => (source, video),
        };
        match self.services.youtube_secrets.get(Secret::RefreshToken) {
            Ok(token) => self.youtube.signed_in = token.is_some(),
            Err(error) => log::warn!("could not read the YouTube sign-in: {error}"),
        }
        self.youtube.secret_tail = match self.services.youtube_secrets.get(Secret::ClientSecret) {
            Ok(secret) => secret.map(|s| crate::ai::tail(&s)),
            Err(error) => {
                log::warn!("could not read the YouTube client secret: {error}");
                None
            }
        };
        let tags = video.tags.join(", ");
        self.youtube.dialog = Some(Draft {
            source,
            video,
            tags,
            client_id: self.prefs.youtube.client_id.clone(),
            client_secret: String::new(),
            error: None,
            outcome: None,
        });
    }

    /// 유튜브에 올리는 중인지(내보내기 포함).
    pub fn is_uploading_to_youtube(&self) -> bool {
        self.youtube.job.is_some()
    }

    /// 유튜브 올리기 창이 열려 있는지.
    pub fn is_youtube_dialog_open(&self) -> bool {
        self.youtube.dialog.is_some()
    }

    /// 올리기나 로그인이 진행 중이다(메뉴를 켜 두어 진행을 다시 볼 수 있게).
    pub(super) fn youtube_busy(&self) -> bool {
        self.youtube.job.is_some() || self.youtube.signing_in.is_some()
    }

    /// 쓸 OAuth 클라이언트: 사용자가 넣은 것, 없으면 빌드에 넣은 것.
    fn youtube_client(&self) -> Result<Option<Client>, String> {
        let id = self.prefs.youtube.client_id.trim();
        if id.is_empty() {
            return Ok(Client::built_in());
        }
        let secret = self.services.youtube_secrets.get(Secret::ClientSecret)?;
        Ok(Some(Client {
            id: id.to_string(),
            secret,
        }))
    }

    /// 창의 오류 칸(창이 닫혀 있으면 상태 표시줄)에 알린다.
    fn youtube_problem(&mut self, text: String) {
        match &mut self.youtube.dialog {
            Some(draft) => draft.error = Some(text),
            None => self.say(MessageKind::Error, text),
        }
    }

    /// 기본 브라우저로 Google 로그인을 연다. 돌아오기를 작업 스레드에서 기다린다.
    fn youtube_sign_in(&mut self) {
        if self.youtube.signing_in.is_some() {
            return;
        }
        let client = match self.youtube_client() {
            Ok(Some(client)) => client,
            Ok(None) => {
                return self.youtube_problem(t!("먼저 OAuth 클라이언트 ID를 넣으세요.").into());
            }
            Err(error) => return self.youtube_problem(error),
        };
        let sign_in = match SignIn::start(&client.id) {
            Ok(sign_in) => sign_in,
            Err(error) => return self.youtube_problem(error.text()),
        };
        self.ctx.open_url(egui::OpenUrl::new_tab(sign_in.url()));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let http = self.services.http.clone();
        let ctx = self.ctx.clone();
        let thread = thread::spawn(move || {
            let result = sign_in.finish(&*http, &client, SIGN_IN_TIMEOUT, &stop);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        if let Some(draft) = &mut self.youtube.dialog {
            draft.error = None;
        }
        self.youtube.signing_in = Some(SignInJob {
            done: rx,
            _worker: Worker {
                cancel,
                thread: Some(thread),
            },
        });
    }

    /// 로그아웃: 키체인에서 갱신 토큰을 지우고, 작업 스레드에서 Google에 취소를 알린다(실패해도 기록만 한다).
    fn youtube_sign_out(&mut self) {
        let token = self.services.youtube_secrets.get(Secret::RefreshToken).ok().flatten();
        if let Err(error) = self.services.youtube_secrets.delete(Secret::RefreshToken) {
            return self.youtube_problem(error);
        }
        self.youtube.signed_in = false;
        self.youtube.access = None;
        let Some(token) = token else { return };
        // 앞의 취소가 아직이면 끝나기를 기다린다.
        self.youtube.revoking = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let http = self.services.http.clone();
        let thread = thread::spawn(move || {
            if let Err(error) = youtube::oauth::revoke(&*http, &token, &stop) {
                log::warn!("could not revoke the YouTube sign-in: {error:?}");
            }
        });
        self.youtube.revoking = Some(Worker {
            cancel,
            thread: Some(thread),
        });
    }

    /// 창의 클라이언트 ID와 보안 비밀번호를 저장한다. 클라이언트가 바뀌면 로그아웃한다(토큰은 클라이언트마다다).
    fn save_youtube_client(&mut self) {
        let Some(draft) = &self.youtube.dialog else { return };
        let id = draft.client_id.trim().to_string();
        let secret = draft.client_secret.trim().to_string();
        let checked = youtube::check_client_id(&id).and_then(|()| match secret.is_empty() {
            true => Ok(()),
            false => youtube::check_client_secret(&secret),
        });
        if let Err(error) = checked {
            return self.youtube_problem(error);
        }
        if !secret.is_empty() {
            if let Err(error) = self.services.youtube_secrets.set(Secret::ClientSecret, &secret) {
                return self.youtube_problem(error);
            }
            self.youtube.secret_tail = Some(crate::ai::tail(&secret));
        }
        let changed = id != self.prefs.youtube.client_id || !secret.is_empty();
        if changed && self.youtube.signed_in {
            self.youtube_sign_out();
        }
        if id != self.prefs.youtube.client_id {
            self.prefs.youtube.client_id = id;
            self.save_prefs();
        }
        if let Some(draft) = &mut self.youtube.dialog {
            draft.client_secret.clear();
            draft.error = None;
        }
    }

    /// 사용자 클라이언트를 지운다(빌드에 넣은 클라이언트가 있으면 그것을 쓴다).
    fn clear_youtube_client(&mut self) {
        if let Err(error) = self.services.youtube_secrets.delete(Secret::ClientSecret) {
            return self.youtube_problem(error);
        }
        self.youtube.secret_tail = None;
        if self.youtube.signed_in {
            self.youtube_sign_out();
        }
        self.prefs.youtube.client_id.clear();
        self.save_prefs();
        if let Some(draft) = &mut self.youtube.dialog {
            draft.client_id.clear();
            draft.client_secret.clear();
            draft.error = None;
        }
    }

    /// "올리기": 시퀀스면 내보내기부터, 파일이면 바로 올린다.
    fn start_youtube_upload(&mut self) {
        if self.youtube.job.is_some() {
            return;
        }
        let Some(draft) = &self.youtube.dialog else { return };
        let mut video = draft.video.clone();
        video.tags = tags_from(&draft.tags);
        let source = draft.source.clone();
        if let Err(problem) = video.check() {
            return self.youtube_problem(problem);
        }
        let client = match self.youtube_client() {
            Ok(Some(client)) => client,
            Ok(None) => return self.youtube_problem(t!("먼저 OAuth 클라이언트 ID를 넣으세요.").into()),
            Err(error) => return self.youtube_problem(error),
        };
        let refresh = match self.services.youtube_secrets.get(Secret::RefreshToken) {
            Ok(Some(refresh)) => refresh,
            Ok(None) => {
                self.youtube.signed_in = false;
                return self.youtube_problem(t!("먼저 Google 계정으로 로그인하세요.").into());
            }
            Err(error) => return self.youtube_problem(error),
        };
        let auth = Auth {
            client,
            refresh,
            access: self.youtube.access.clone(),
        };
        if let Some(draft) = &mut self.youtube.dialog {
            draft.error = None;
            draft.outcome = None;
        }
        let shown = (source.clone(), video.clone());
        let job = match source {
            Source::File(file) => {
                // curl에 그대로 넘길 수 없는 이름(Windows의 한글 이름 등)이면 임시 폴더에 영문 이름으로 걸어 올린다.
                let folder = if crate::ai::curl::can_upload(&file) {
                    None
                } else {
                    match UploadFolder::new() {
                        Ok(folder) => Some(folder),
                        Err(e) => return self.youtube_problem(tf!("임시 폴더를 만들지 못했습니다: {e}", e)),
                    }
                };
                let stage = folder.as_ref().map(|f| f.0.clone());
                Job {
                    shown,
                    phase: self.spawn_youtube_upload(file, stage, video, auth),
                    folder,
                }
            }
            Source::Sequence => match self.export_for_youtube(shown, video, auth) {
                Ok(job) => job,
                Err(error) => return self.youtube_problem(error),
            },
        };
        self.youtube.job = Some(job);
    }

    /// 지금 시퀀스를 임시 폴더로 내보내기 시작한다.
    fn export_for_youtube(&mut self, shown: (Source, Video), video: Video, auth: Auth) -> Result<Job, String> {
        let Some(sequence) = self.project.sequence() else {
            return Err(t!("내보낼 시퀀스를 여세요").into());
        };
        let tools = match (&self.tools, &self.encoders) {
            (Ok(tools), Some(Ok(_))) if self.project.can_export() => tools.clone(),
            _ => return Err(t!("지금은 시퀀스를 내보낼 수 없습니다.").into()),
        };
        let output = sequence.output();
        let preset = find_preset(youtube_preset(output.width, output.height)).expect("a built-in preset");
        let marked = !sequence.marks().is_empty();
        let folder = UploadFolder::new().map_err(|e| tf!("임시 폴더를 만들지 못했습니다: {e}", e))?;
        let mut form = ExportForm::new(preset.settings.clone());
        form.file_name = "upload".into();
        form.location = folder.0.display().to_string();
        form.preset = preset.name.to_string();
        form.range = if marked {
            ExportRange::InOut
        } else {
            ExportRange::Entire
        };
        // 숨은 x264 속도는 내보내기 화면의 것을 쓴다.
        form.settings.preset = self.export_form.settings.preset.clone();
        let saved = std::mem::replace(&mut self.export_form, form);
        let prepared = self.prepare_export();
        self.export_form = saved;
        let prepared = prepared?;
        self.pause();
        let ctx = self.ctx.clone();
        let export = ExportJob::start(
            &tools,
            prepared.plan,
            &prepared.destination,
            &prepared.settings,
            move || ctx.request_repaint(),
        )
        .map_err(|e| crate::text::export_error(&e))?;
        Ok(Job {
            shown,
            phase: Phase::Exporting(Box::new(Exporting {
                export,
                _captions: prepared.captions,
                video,
                auth,
            })),
            folder: Some(folder),
        })
    }

    /// 작업 스레드에서 `file`을 올리기 시작한다. `stage`가 있으면 먼저 그 폴더에 영문 이름으로 건다([`staged`]).
    fn spawn_youtube_upload(&self, file: PathBuf, stage: Option<PathBuf>, video: Video, mut auth: Auth) -> Phase {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let sent = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
        let counter = sent.clone();
        let http = self.services.http.clone();
        let ctx = self.ctx.clone();
        let thread = thread::spawn(move || {
            let progress = |done: u64, total: u64| {
                counter[0].store(done, Ordering::Release);
                counter[1].store(total, Ordering::Release);
                ctx.request_repaint();
            };
            let result = match stage.map(|dir| staged(&file, &dir)).transpose() {
                Ok(staged) => youtube::upload(
                    &*http,
                    &mut auth,
                    staged.as_deref().unwrap_or(&file),
                    &video,
                    &progress,
                    &stop,
                ),
                Err(e) => Err(YoutubeError::Message(tf!("올릴 파일을 준비하지 못했습니다: {e}", e))),
            };
            let _ = tx.send((result, auth));
            ctx.request_repaint();
        });
        Phase::Uploading {
            done: rx,
            sent,
            worker: Worker {
                cancel,
                thread: Some(thread),
            },
        }
    }

    /// 로그인과 올리기의 진행·결과를 받는다.
    pub(super) fn pump_youtube(&mut self) {
        if let Some(result) = self.youtube.signing_in.as_ref().and_then(|j| j.done.try_recv().ok()) {
            self.youtube.signing_in = None;
            self.signed_in_to_youtube(result);
        }
        let Some(job) = &self.youtube.job else { return };
        match &job.phase {
            Phase::Exporting(exporting) => match exporting.export.status() {
                ExportStatus::Running { .. } => {}
                ExportStatus::Succeeded(file) => {
                    if let Some(Job {
                        shown,
                        phase: Phase::Exporting(exporting),
                        folder,
                    }) = self.youtube.job.take()
                    {
                        let Exporting { video, auth, .. } = *exporting;
                        let phase = self.spawn_youtube_upload(file, None, video, auth);
                        self.youtube.job = Some(Job { shown, phase, folder });
                    }
                }
                ExportStatus::Failed(error) => {
                    self.finish_youtube(Err(YoutubeError::Message(crate::text::export_error(&error))), None)
                }
                ExportStatus::Cancelled => self.finish_youtube(Err(YoutubeError::Cancelled), None),
            },
            Phase::Uploading { done, .. } => {
                if let Ok((result, auth)) = done.try_recv() {
                    self.finish_youtube(result, Some(auth));
                }
            }
        }
    }

    fn signed_in_to_youtube(&mut self, result: Result<Granted, YoutubeError>) {
        let granted = match result {
            Ok(granted) => granted,
            Err(YoutubeError::Cancelled) => return,
            Err(error) => return self.youtube_problem(error.text()),
        };
        // 로그인할 때는 늘 갱신 토큰이 온다([`youtube::oauth::exchange_code`]).
        let Some(refresh) = granted.refresh else { return };
        if let Err(error) = self.services.youtube_secrets.set(Secret::RefreshToken, &refresh) {
            return self.youtube_problem(error);
        }
        self.youtube.signed_in = true;
        self.youtube.access = Some(granted.access);
        if let Some(draft) = &mut self.youtube.dialog {
            draft.error = None;
        } else {
            self.say(MessageKind::Success, t!("Google 계정으로 로그인했습니다."));
        }
    }

    /// 올리기가 끝났다. 임시 폴더를 지우고 결과를 알린다.
    fn finish_youtube(&mut self, result: Result<Uploaded, YoutubeError>, auth: Option<Auth>) {
        self.youtube.job = None;
        if let Some(auth) = auth {
            self.youtube.access = auth.access;
            // 갱신하며 새 갱신 토큰을 받았으면 바꿔 둔다.
            let stored = self.services.youtube_secrets.get(Secret::RefreshToken).ok().flatten();
            if result != Err(YoutubeError::SignInAgain)
                && stored.is_some_and(|s| s != auth.refresh)
                && let Err(error) = self.services.youtube_secrets.set(Secret::RefreshToken, &auth.refresh)
            {
                log::warn!("could not keep the new YouTube sign-in: {error}");
            }
        }
        let outcome = match result {
            Ok(uploaded) => {
                let link = uploaded.link();
                self.say(MessageKind::Success, tf!("유튜브에 올렸습니다: {link}", link));
                Some(Ok(link))
            }
            Err(YoutubeError::Cancelled) => {
                self.say(MessageKind::Info, t!("유튜브 올리기를 취소했습니다."));
                None
            }
            Err(error) => {
                if error == YoutubeError::SignInAgain {
                    let _ = self.services.youtube_secrets.delete(Secret::RefreshToken);
                    self.youtube.signed_in = false;
                    self.youtube.access = None;
                }
                let text = error.text();
                self.say(MessageKind::Error, tf!("유튜브에 올리지 못했습니다. {text}", text));
                Some(Err(text))
            }
        };
        if let Some(draft) = &mut self.youtube.dialog {
            draft.outcome = outcome;
        }
    }

    /// 상태 표시줄과 창의 취소 단추.
    pub(super) fn cancel_youtube(&mut self) {
        let Some(job) = &self.youtube.job else { return };
        match &job.phase {
            Phase::Exporting(exporting) => exporting.export.cancel(),
            Phase::Uploading { worker, .. } => worker.cancel.store(true, Ordering::Release),
        }
    }

    /// 창을 닫을 때: 로그인·올리기·토큰 취소를 멈추고 끝날 때까지 기다린다.
    pub(super) fn stop_youtube(&mut self) {
        self.youtube.signing_in = None;
        self.youtube.job = None;
        self.youtube.revoking = None;
    }

    /// 상태 표시줄에 보일 진행: (취소 단추 이름, 진행).
    pub(super) fn youtube_status(&self) -> Option<(&'static str, String)> {
        let job = self.youtube.job.as_ref()?;
        let (text, _) = job_progress(job);
        Some((t!("유튜브 올리기 취소"), text))
    }

    pub(super) fn youtube_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.youtube.dialog.take() else {
            return;
        };
        // 오래 걸리는 일의 진행을 다시 그린다.
        if self.youtube.job.is_some() || self.youtube.signing_in.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let mut click = None;
        let mut close = false;
        let running = self.youtube.job.is_some();
        let progress = self.youtube.job.as_ref().map(job_progress);
        let signing_in = self.youtube.signing_in.is_some();
        let signed_in = self.youtube.signed_in;
        let built_in = Client::built_in().is_some();
        let has_client = built_in || !self.prefs.youtube.client_id.trim().is_empty();
        let mut video = draft.video.clone();
        video.tags = tags_from(&draft.tags);
        let problem = video.check().err();
        let source_note = match &draft.source {
            Source::Sequence => self.project.sequence().map(|s| {
                let output = s.output();
                let preset = t_dyn(youtube_preset(output.width, output.height));
                let mut note = tf!("지금 시퀀스를 ‘{preset}’ 사전 설정으로 내보낸 뒤 올립니다.", preset);
                if !s.marks().is_empty() {
                    note.push(' ');
                    note.push_str(t!("시작·끝 표시 구간만 올립니다."));
                }
                note
            }),
            Source::File(path) => Some(tf!(
                "파일: {name}",
                name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            )),
        };
        let source_ready = match &draft.source {
            Source::Sequence => self.project.duration() > 0,
            Source::File(path) => path.is_file(),
        };
        let can_upload = !running && signed_in && has_client && problem.is_none() && source_ready;
        let secret_tail = self.youtube.secret_tail.clone();
        let saved_id = self.prefs.youtube.client_id.clone();

        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("youtube-upload"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(520.0);
                let note = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).size(11.0).color(theme::text_dim()));
                };
                ui.label(
                    RichText::new(t!("유튜브에 올리기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);

                // 계정.
                ui.horizontal(|ui| {
                    let (status, button) = if signing_in {
                        (t!("브라우저에서 Google 계정으로 로그인하세요…"), Some((t!("로그인 취소"), Click::CancelSignIn)))
                    } else if signed_in {
                        (t!("Google 계정으로 로그인했습니다."), Some((t!("로그아웃"), Click::SignOut)))
                    } else {
                        (t!("유튜브에 올리려면 Google 계정으로 로그인하세요."), None)
                    };
                    if signing_in {
                        ui.spinner();
                    }
                    ui.label(status);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match button {
                        Some((name, what)) => {
                            if ui.add_enabled(!running, egui::Button::new(name)).clicked() {
                                click = Some(what);
                            }
                        }
                        None => {
                            if ui
                                .add_enabled(has_client, egui::Button::new(t!("Google 계정으로 로그인")))
                                .clicked()
                            {
                                click = Some(Click::SignIn);
                            }
                        }
                    });
                });
                if let Some(error) = &draft.error {
                    ui.label(RichText::new(error).color(theme::DANGER));
                }

                // OAuth 클라이언트.
                egui::CollapsingHeader::new(t!("OAuth 클라이언트"))
                    .id_salt("youtube-client")
                    .default_open(!has_client)
                    .show(ui, |ui| {
                        note(
                            ui,
                            t!(
                                "Google Cloud 콘솔에서 프로젝트를 만들고 YouTube Data API v3를 켠 뒤, API 및 서비스 ▸ 사용자 인증 정보 ▸ 사용자 인증 정보 만들기 ▸ OAuth 클라이언트 ID에서 애플리케이션 유형을 ‘데스크톱 앱’으로 만드세요. 만든 클라이언트 ID와 보안 비밀번호를 여기에 넣습니다. 테스트 중인 앱이면 OAuth 동의 화면의 테스트 사용자에 이 Google 계정을 넣어야 합니다."
                            ),
                        );
                        if built_in {
                            note(ui, t!("이 빌드에는 기본 클라이언트가 들어 있어 비워 두어도 됩니다."));
                        }
                        egui::Grid::new("youtube-client-grid")
                            .num_columns(2)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(t!("클라이언트 ID"));
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut draft.client_id)
                                        .hint_text("….apps.googleusercontent.com")
                                        .desired_width(340.0),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("클라이언트 ID"))
                                });
                                ui.end_row();
                                ui.label(t!("보안 비밀번호"));
                                ui.horizontal(|ui| {
                                    let field = ui.add(
                                        egui::TextEdit::singleline(&mut draft.client_secret)
                                            .password(true)
                                            .hint_text(match &secret_tail {
                                                Some(tail) => format!("••••{tail}"),
                                                None => String::new(),
                                            })
                                            .desired_width(240.0),
                                    );
                                    field.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::PasswordInput,
                                            true,
                                            t!("보안 비밀번호"),
                                        )
                                    });
                                });
                                ui.end_row();
                            });
                        ui.horizontal(|ui| {
                            let id = draft.client_id.trim();
                            let changed = !id.is_empty() && (id != saved_id || !draft.client_secret.trim().is_empty());
                            if ui
                                .add_enabled(changed && !running, egui::Button::new(t!("클라이언트 저장")))
                                .clicked()
                            {
                                click = Some(Click::SaveClient);
                            }
                            let stored = !saved_id.is_empty() || secret_tail.is_some();
                            if ui
                                .add_enabled(stored && !running, egui::Button::new(t!("클라이언트 지우기")))
                                .clicked()
                            {
                                click = Some(Click::ClearClient);
                            }
                        });
                        note(ui, t!("보안 비밀번호와 로그인 토큰은 이 컴퓨터의 키체인에만 저장됩니다."));
                    });
                ui.add_space(6.0);

                // 영상 정보.
                ui.add_enabled_ui(!running, |ui| {
                    egui::Grid::new("youtube-video")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(t!("제목"));
                            ui.horizontal(|ui| {
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut draft.video.title).desired_width(340.0),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("제목"))
                                });
                                note(ui, &format!("{}/{TITLE_MAX}", draft.video.title.trim().chars().count()));
                            });
                            ui.end_row();
                            ui.label(t!("설명"));
                            ui.vertical(|ui| {
                                let field = ui.add(
                                    egui::TextEdit::multiline(&mut draft.video.description)
                                        .desired_rows(3)
                                        .desired_width(380.0),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t!("설명"))
                                });
                                note(
                                    ui,
                                    &format!("{}/{DESCRIPTION_MAX}", draft.video.description.chars().count()),
                                );
                            });
                            ui.end_row();
                            ui.label(tc!("youtube", "태그"));
                            let field = ui.add(
                                egui::TextEdit::singleline(&mut draft.tags)
                                    .hint_text(t!("쉼표로 나눕니다"))
                                    .desired_width(380.0),
                            );
                            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tc!("youtube", "태그")));
                            ui.end_row();
                            ui.label(t!("카테고리"));
                            let current = CATEGORIES
                                .iter()
                                .find(|(id, _)| *id == draft.video.category)
                                .map_or("", |(_, name)| t_dyn(name));
                            let combo = egui::ComboBox::from_id_salt("youtube-category")
                                .selected_text(current)
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    theme::menu_style(ui.style_mut());
                                    for (id, name) in CATEGORIES {
                                        if ui.selectable_label(draft.video.category == id, t_dyn(name)).clicked() {
                                            draft.video.category = id.to_string();
                                        }
                                    }
                                });
                            combo
                                .response
                                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("카테고리")));
                            ui.end_row();
                            ui.label(t!("공개 범위"));
                            let combo = egui::ComboBox::from_id_salt("youtube-privacy")
                                .selected_text(draft.video.privacy.name())
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    theme::menu_style(ui.style_mut());
                                    for privacy in Privacy::ALL {
                                        if ui.selectable_label(draft.video.privacy == privacy, privacy.name()).clicked()
                                        {
                                            draft.video.privacy = privacy;
                                        }
                                    }
                                });
                            combo.response.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("공개 범위"))
                            });
                            ui.end_row();
                            ui.label(t!("시청자층"));
                            ui.vertical(|ui| {
                                for (kids, name) in [
                                    (true, t!("예, 아동용입니다")),
                                    (false, t!("아니요, 아동용이 아닙니다")),
                                ] {
                                    if ui.radio(draft.video.made_for_kids == Some(kids), name).clicked() {
                                        draft.video.made_for_kids = Some(kids);
                                    }
                                }
                                note(
                                    ui,
                                    t!("YouTube는 모든 영상에 아동용인지 밝히도록 요구합니다. 직접 고르세요."),
                                );
                            });
                            ui.end_row();
                        });
                });
                ui.add_space(6.0);
                if let Some(source_note) = &source_note {
                    note(ui, source_note);
                }
                if let Some(problem) = problem.as_deref().filter(|_| !running) {
                    ui.label(RichText::new(problem).size(11.5).color(theme::WARNING));
                }
                if let Some((text, fraction)) = &progress {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(text.as_str());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(t!("취소")).clicked() {
                                click = Some(Click::Cancel);
                            }
                        });
                    });
                    ui.add(egui::ProgressBar::new(*fraction).fill(theme::accent()));
                }
                match &draft.outcome {
                    Some(Ok(link)) => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("올렸습니다:")).color(theme::SUCCESS));
                            ui.hyperlink(link);
                        });
                    }
                    Some(Err(error)) => {
                        ui.label(RichText::new(error).color(theme::DANGER));
                    }
                    None => {}
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    close = ui.button(t!("닫기")).clicked();
                    if ui.add_enabled(can_upload, egui::Button::new(t!("올리기"))).clicked() {
                        click = Some(Click::Upload);
                    }
                });
            });
        let closing = close || modal.should_close();
        self.youtube.dialog = Some(draft);
        match click {
            Some(Click::SignIn) => self.youtube_sign_in(),
            Some(Click::CancelSignIn) => self.youtube.signing_in = None,
            Some(Click::SignOut) => self.youtube_sign_out(),
            Some(Click::SaveClient) => self.save_youtube_client(),
            Some(Click::ClearClient) => self.clear_youtube_client(),
            Some(Click::Upload) => self.start_youtube_upload(),
            Some(Click::Cancel) => self.cancel_youtube(),
            None => {}
        }
        // 닫아도 올리기는 계속된다(상태 표시줄). 브라우저 로그인 대기는 멈춘다.
        if closing {
            self.youtube.dialog = None;
            self.youtube.signing_in = None;
        }
    }
}

/// `file`을 `dir`에 영문 이름(`upload.확장자`)으로 둔다. 하드 링크로 걸고, 안 되면(다른 드라이브 등) 복사한다.
fn staged(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()));
    let to = dir.join(ext.map_or_else(|| "upload".to_string(), |e| format!("upload.{e}")));
    if std::fs::hard_link(file, &to).is_err() {
        std::fs::copy(file, &to)?;
    }
    Ok(to)
}

/// 작업의 진행 문장과 비율.
fn job_progress(job: &Job) -> (String, f32) {
    match &job.phase {
        Phase::Exporting(exporting) => {
            let progress = match exporting.export.status() {
                ExportStatus::Running { progress } => progress,
                _ => 1.0,
            };
            let percent = (progress * 100.0).floor() as u32;
            (tf!("유튜브용으로 내보내는 중… {percent}%", percent), progress)
        }
        Phase::Uploading { sent, .. } => {
            let (done, total) = (sent[0].load(Ordering::Acquire), sent[1].load(Ordering::Acquire));
            let fraction = if total == 0 { 0.0 } else { done as f32 / total as f32 };
            let percent = (fraction * 100.0).floor() as u32;
            (tf!("유튜브에 올리는 중… {percent}%", percent), fraction)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_by_nine_sequences_use_the_youtube_presets() {
        assert_eq!(youtube_preset(1920, 1080), "YouTube 1080p Full HD");
        assert_eq!(youtube_preset(3840, 2160), "YouTube 2160p 4K Ultra HD");
        // 세로·다른 크기는 늘이지 않고 시퀀스 크기 그대로.
        assert_eq!(youtube_preset(1080, 1920), DEFAULT_PRESET);
        assert_eq!(youtube_preset(1280, 720), DEFAULT_PRESET);
        for name in [youtube_preset(1920, 1080), youtube_preset(3840, 2160), DEFAULT_PRESET] {
            assert!(find_preset(name).is_some(), "{name}");
        }
    }

    #[test]
    fn files_with_names_curl_cannot_take_are_staged_under_a_plain_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("여름 휴가.MOV");
        std::fs::write(&file, b"movie").unwrap();
        let stage = dir.path().join("stage");
        std::fs::create_dir(&stage).unwrap();
        let to = staged(&file, &stage).unwrap();
        assert_eq!(to, stage.join("upload.MOV"));
        assert_eq!(std::fs::read(&to).unwrap(), b"movie");
        assert!(crate::ai::curl::can_upload(&to));
        // 확장자가 영문이 아니면 이름만 둔다.
        let odd = dir.path().join("영상.영상");
        std::fs::write(&odd, b"x").unwrap();
        let other = dir.path().join("other");
        std::fs::create_dir(&other).unwrap();
        assert_eq!(staged(&odd, &other).unwrap(), other.join("upload"));
    }
}
