//! Katarina 글자 엔진. FilmCraft의 글자 엔진(`crates/text`)과 같은 규칙으로 글꼴을 고르고, 글자 모양을 잡아
//! 줄을 배치하고, 그래픽 레이어(글자·도형)를 그린다. 그리기는 직접 한다(윤곽선 채우기, 거리 변환으로 선,
//! 상자 흐림으로 그림자).

pub mod draw;
pub mod fonts;
pub mod layout;
pub mod mask;
pub mod raster;
