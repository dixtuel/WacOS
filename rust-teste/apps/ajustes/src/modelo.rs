//! ajustes.h: o modelo das páginas — uma linha dentro de um grupo (caixa arredondada), como nas listas do Ajustes do Mac.
#![allow(dead_code)]

use std::rc::Rc;

use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::{Cor, Ponto, RectF};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Kind {
    #[default]
    Value,
    Toggle,
    Popup,
    Slider,
    Link,
    Button,
    Custom,
}

/// cores, fontes e pincel do quadro atual
#[derive(Clone)]
pub struct Ctx {
    pub rt: ID2D1RenderTarget,
    pub br: ID2D1SolidColorBrush,
    pub dark: bool,
    pub text: Cor,
    pub text2: Cor,
    pub text3: Cor,
    pub accent: Cor,
    pub line: Cor,
    pub group: Cor,
    pub control: Cor,
    pub body: IDWriteTextFormat,
    pub note: IDWriteTextFormat,
    pub bold: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub glyph: IDWriteTextFormat,
    pub glyph_small: IDWriteTextFormat,
    pub center: IDWriteTextFormat,
    pub note_center: IDWriteTextFormat,
    /// 11 pt em negrito, centrado (rótulo escolhido das miniaturas do macOS 27)
    pub note_bold_center: IDWriteTextFormat,
}

pub type F0 = Rc<dyn Fn()>;
pub type FStr = Rc<dyn Fn() -> String>;
pub type FBool = Rc<dyn Fn() -> bool>;
pub type FSetBool = Rc<dyn Fn(bool)>;
pub type FInt = Rc<dyn Fn() -> i32>;
pub type FSetInt = Rc<dyn Fn(i32)>;
pub type FFloat = Rc<dyn Fn() -> f32>;
pub type FSetFloat = Rc<dyn Fn(f32)>;
pub type FReadout = Rc<dyn Fn(f32) -> String>;
pub type FDraw = Rc<dyn Fn(&Ctx, RectF)>;
pub type FClickAt = Rc<dyn Fn(Ponto, RectF)>;
pub type FDot = Rc<dyn Fn(i32) -> Cor>;
pub type Builder = Rc<dyn Fn() -> Page>;

#[derive(Clone)]
pub struct Row {
    pub kind: Kind,
    pub label: String,
    /// texto cinza, menor, embaixo do rótulo
    pub detail: String,
    /// ícone em quadradinho colorido à esquerda (opcional)
    pub icon: u16,
    pub icon_color: u32,
    pub enabled: bool,
    /// Value/Popup/Link: texto à direita
    pub value: Option<FStr>,
    pub literal_value: bool,
    pub get: Option<FBool>,
    pub set: Option<FSetBool>,
    pub options: Vec<String>,
    pub get_idx: Option<FInt>,
    pub set_idx: Option<FSetInt>,
    pub min: f32,
    pub max: f32,
    pub get_f: Option<FFloat>,
    pub set_f: Option<FSetFloat>,
    /// Sliders with a numeric readout preview locally and commit on release.
    pub slider_readout: Option<FReadout>,
    pub min_glyph: String,
    pub max_glyph: String,
    /// Slider: valor padrão (marca "Padrão" embaixo e ímã ao arrastar)
    pub has_def: bool,
    pub def: f32,
    pub click: Option<F0>,
    pub button: String,
    /// Custom: altura (pt); nas outras, > 0 fixa a altura
    pub height: f32,
    pub height_for_width: Option<Rc<dyn Fn(f32) -> f32>>,
    /// sem a divisória em cima (continua a linha de cima)
    pub no_line: bool,
    /// Slider/Popup no desenho do macOS 27 (Aparência)
    pub gg: bool,
    /// Popup do macOS 27: bolinha da opção (a < 0: degradê "automático")
    pub dot: Option<FDot>,
    pub draw: Option<FDraw>,
    pub click_at: Option<FClickAt>,
    /// nota (paginas::note): o texto fica em `label` e a altura segue o número de linhas
    pub nota: bool,
}
impl Default for Row {
    fn default() -> Self {
        Row {
            kind: Kind::Value,
            label: String::new(),
            detail: String::new(),
            icon: 0,
            icon_color: 0,
            enabled: true,
            value: None,
            literal_value: false,
            get: None,
            set: None,
            options: Vec::new(),
            get_idx: None,
            set_idx: None,
            min: 0.0,
            max: 1.0,
            get_f: None,
            set_f: None,
            slider_readout: None,
            min_glyph: String::new(),
            max_glyph: String::new(),
            has_def: false,
            def: 0.0,
            click: None,
            button: String::new(),
            height: 0.0,
            height_for_width: None,
            no_line: false,
            gg: false,
            dot: None,
            draw: None,
            click_at: None,
            nota: false,
        }
    }
}
#[derive(Clone)]
pub struct Group {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    /// false: sem caixa (ex.: a grade de imagens de fundo)
    pub boxed: bool,
}
impl Default for Group {
    fn default() -> Self {
        Group { title: String::new(), subtitle: String::new(), rows: Vec::new(), boxed: true }
    }
}
#[derive(Clone, Default)]
pub struct Page {
    pub title: String,
    pub groups: Vec<Group>,
    /// When present, only rebuild on the existing refresh tick if state changed.
    pub refresh_when_idle: Option<FBool>,
}
pub struct SideItem {
    pub name: String,
    pub glyph: u16,
    pub color: u32,
    pub build: Builder,
    /// itens com o mesmo número ficam juntos (espaço entre grupos)
    pub group: i32,
    /// busca
    pub keywords: String,
    /// --pagina=<id> e links ms-settings
    pub id: String,
}
