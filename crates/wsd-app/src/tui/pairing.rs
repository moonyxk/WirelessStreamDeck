#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PairingInput {
    code: String,
}

impl PairingInput {
    pub fn push(&mut self, character: char) -> bool {
        if character.is_ascii_digit() && self.code.len() < 6 {
            self.code.push(character);
            true
        } else {
            false
        }
    }

    pub fn pop(&mut self) {
        self.code.pop();
    }

    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    #[must_use]
    pub fn ready(&self) -> bool {
        self.code.len() == 6
    }

    pub fn replace(&mut self, code: impl Into<String>) {
        self.code = code.into().chars().take(6).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::PairingInput;

    #[test]
    fn pairing_input_accepts_only_six_ascii_digits() {
        let mut input = PairingInput::default();
        assert!(!input.push('x'));
        for digit in "1234567".chars() {
            input.push(digit);
        }
        assert_eq!(input.code(), "123456");
        assert!(input.ready());
        input.pop();
        assert_eq!(input.code(), "12345");
        assert!(!input.ready());

        input.replace("a\u{e9}bcdefg");
        assert_eq!(input.code(), "a\u{e9}bcde");
    }
}
