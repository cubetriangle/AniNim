//! The number typed during G, R or S: S, Y, 0.5 halves the height.
use eframe::egui::Key;

/// What a key does to the number. On keyboards whose digits need Shift (AZERTY), the digit row
/// works without it: such a key has no letter of its own, or gives a sign that means nothing here.
fn meaning(key: Key, physical: Option<Key>) -> Option<char> {
    let direct = |k: Key| Some(match k {
        Key::Num0 => '0', Key::Num1 => '1', Key::Num2 => '2', Key::Num3 => '3', Key::Num4 => '4',
        Key::Num5 => '5', Key::Num6 => '6', Key::Num7 => '7', Key::Num8 => '8', Key::Num9 => '9',
        Key::Period | Key::Comma => '.',
        // "=" is the neighbour of "-", easily pressed in its place.
        Key::Minus | Key::Equals => '-',
        Key::Plus => '+', Key::Backspace => '<',
        _ => return None,
    });
    direct(key).or_else(|| physical.and_then(direct).filter(|c| c.is_ascii_digit()))
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Typed { text: String, minus: bool }
impl Typed {
    /// Whether the key was for the number.
    pub fn press(&mut self, key: Key, physical: Option<Key>) -> bool {
        let Some(c) = meaning(key, physical) else { return false };
        match c {
            // The sign can come at any time, also after the digits; once more takes it back.
            '-' => self.minus = !self.minus,
            '+' => self.minus = false,
            '<' => if self.text.pop().is_none() { self.minus = false },
            '.' if self.text.contains('.') => {}
            c => if self.text.len() < 10 { self.text.push(c) },
        }
        true
    }
    /// A number is being typed: the pointer no longer counts.
    pub fn on(&self) -> bool { self.minus || !self.text.is_empty() }
    /// Nothing yet after a lone sign or point.
    pub fn value(&self) -> Option<f32> { self.text.parse::<f32>().ok().map(|v| if self.minus { -v } else { v }) }
    pub fn shown(&self) -> String { format!("{}{}", if self.minus { "-" } else { "" }, self.text) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn typed(keys: &[Key]) -> Typed { let mut t = Typed::default(); for k in keys { assert!(t.press(*k, None)) } t }
    #[test]
    fn numbers_and_their_sign() {
        use Key::*;
        assert_eq!(typed(&[Num0, Period, Num5]).value(), Some(0.5));
        assert_eq!(typed(&[Comma, Num5]).value(), Some(0.5), "a comma, as in French");
        assert_eq!(typed(&[Minus, Num2, Num0]).value(), Some(-20.0));
        for k in [Minus, Equals] { assert_eq!(typed(&[Num2, Num0, k]).value(), Some(-20.0), "after the digits too") }
        assert_eq!(typed(&[Num2, Minus, Minus]).value(), Some(2.0));
        assert_eq!(typed(&[Num2, Minus, Plus]).value(), Some(2.0));
        assert_eq!(typed(&[Num1, Period, Num2, Period, Num3]).value(), Some(1.23));
        assert_eq!((typed(&[Minus]).value(), typed(&[Minus]).on(), typed(&[Period]).value()), (None, true, None));
        let t = typed(&[Minus, Num1, Backspace, Backspace]);
        assert!(!t.on(), "erased: back to the pointer");
    }
    #[test]
    fn the_digit_row_of_an_azerty_keyboard() {
        let mut t = Typed::default();
        // The keys of 1 (no egui key of its own), 4 (an apostrophe) and 6 (a minus).
        assert!(t.press(Key::Num1, Some(Key::Num1)) && t.press(Key::Quote, Some(Key::Num4)) && t.press(Key::Minus, Some(Key::Num6)));
        assert_eq!(t.value(), Some(-14.0));
        assert!(!t.press(Key::M, Some(Key::Semicolon)) && !t.press(Key::X, Some(Key::X)));
    }
}
