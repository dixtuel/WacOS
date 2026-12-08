//! Cursor e seleção do campo do Spotlight. A posição é contada a partir do FIM do texto: quem troca o texto inteiro (voz,
//! reabrir, limpar) não precisa saber do cursor, que fica no fim.

#[derive(Default, Clone, Copy)]
pub struct Cursor {
    /// caracteres depois do cursor
    atras: usize,
    /// a outra ponta da seleção, também contada do fim
    marca: Option<usize>,
}

fn byte(q: &str, i: usize) -> usize {
    q.char_indices().nth(i).map(|x| x.0).unwrap_or(q.len())
}

impl Cursor {
    pub fn fim(&mut self) {
        *self = Cursor::default();
    }
    /// posição do cursor, em caracteres do começo
    pub fn pos(&self, q: &str) -> usize {
        let n = q.chars().count();
        n - self.atras.min(n)
    }
    /// o trecho selecionado (começo, fim), em caracteres
    pub fn selecao(&self, q: &str) -> Option<(usize, usize)> {
        let n = q.chars().count();
        let m = n - self.marca?.min(n);
        let p = self.pos(q);
        (m != p).then(|| (m.min(p), m.max(p)))
    }
    pub fn texto_selecionado(&self, q: &str) -> Option<String> {
        self.selecao(q).map(|(a, b)| q[byte(q, a)..byte(q, b)].to_string())
    }
    /// leva o cursor a `i`; `estende` (Shift ou arrastando) mantém a outra ponta
    pub fn vai(&mut self, q: &str, i: usize, estende: bool) {
        let n = q.chars().count();
        if !estende {
            self.marca = None;
        } else if self.marca.is_none() {
            self.marca = Some(n - self.pos(q));
        }
        self.atras = n - i.min(n);
    }
    /// esquerda (-1) ou direita (+1); `palavra`: com Ctrl
    pub fn anda(&mut self, q: &str, dir: i32, palavra: bool, estende: bool) {
        if !estende {
            if let Some((a, b)) = self.selecao(q) {
                self.vai(q, if dir < 0 { a } else { b }, false);
                return;
            }
        }
        let c: Vec<char> = q.chars().collect();
        let mut i = self.pos(q) as i32;
        let n = c.len() as i32;
        if palavra {
            let espaco = |k: i32| c[k as usize].is_whitespace();
            if dir < 0 {
                while i > 0 && espaco(i - 1) {
                    i -= 1;
                }
                while i > 0 && !espaco(i - 1) {
                    i -= 1;
                }
            } else {
                while i < n && !espaco(i) {
                    i += 1;
                }
                while i < n && espaco(i) {
                    i += 1;
                }
            }
        } else {
            i = (i + dir).clamp(0, n);
        }
        self.vai(q, i as usize, estende);
    }
    fn troca(&mut self, q: &mut String, a: usize, b: usize, por: &str) {
        let depois = q.chars().count() - b;
        q.replace_range(byte(q, a)..byte(q, b), por);
        self.atras = depois;
        self.marca = None;
    }
    /// escreve no lugar da seleção (ou no cursor), até `max` caracteres no total
    pub fn insere(&mut self, q: &mut String, t: &str, max: usize) {
        let p = self.pos(q);
        let (a, b) = self.selecao(q).unwrap_or((p, p));
        let cabe = max.saturating_sub(q.chars().count() - (b - a));
        let t: String = t.chars().take(cabe).collect();
        self.troca(q, a, b, &t);
    }
    /// Backspace (-1) ou Delete (+1); `palavra`: com Ctrl
    pub fn apaga(&mut self, q: &mut String, dir: i32, palavra: bool) {
        if self.selecao(q).is_none() {
            self.marca = None;
            self.anda(q, dir, palavra, true);
        }
        if let Some((a, b)) = self.selecao(q) {
            self.troca(q, a, b, "");
        } else {
            self.marca = None;
        }
    }
}

#[cfg(test)]
mod testes {
    use super::Cursor;
    #[test]
    fn escreve_apaga_e_seleciona_no_meio() {
        let mut q = String::from("canción nueva");
        let mut c = Cursor::default();
        assert_eq!(c.pos(&q), 13);
        c.anda(&q, -1, true, false); // antes de "nueva"
        c.insere(&mut q, "muy ", 200);
        assert_eq!(q, "canción muy nueva");
        c.apaga(&mut q, -1, false);
        c.apaga(&mut q, 1, false);
        assert_eq!(q, "canción muyueva");
        c.vai(&q, 0, false);
        c.anda(&q, 1, true, true);
        assert_eq!(c.texto_selecionado(&q).as_deref(), Some("canción "));
        c.insere(&mut q, "X", 200);
        assert_eq!((q.as_str(), c.pos(&q)), ("Xmuyueva", 1));
        c.apaga(&mut q, -1, false);
        c.apaga(&mut q, -1, false); // no começo não apaga nada
        assert_eq!(q, "muyueva");
    }
    #[test]
    fn quem_troca_o_texto_nao_quebra_o_cursor() {
        let mut c = Cursor::default();
        c.vai("um texto grande", 2, false);
        assert_eq!(c.pos("ab"), 0);
        c.fim();
        assert_eq!(c.pos("ab"), 2);
    }
}
