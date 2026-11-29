//! The launcher's calculator: arithmetic, powers, a few functions and
//! constants.

/// Deepest nesting accepted, so hostile input cannot exhaust the stack.
const MAX_DEPTH: u32 = 64;

struct Parser<'a> {
    rest: &'a str,
    depth: u32,
    operations: u32,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        self.rest = self.rest.trim_start();
        self.rest.chars().next()
    }

    fn eat(&mut self, wanted: &[char]) -> Option<char> {
        let c = self.peek().filter(|c| wanted.contains(c))?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(op) = self.eat(&['+', '-', '−']) {
            let next = self.product()?;
            self.operations += 1;
            if op == '+' {
                value += next;
            } else {
                value -= next;
            }
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(op) = self.eat(&['*', '/', '%', '×', '÷', 'x']) {
            let next = self.signed()?;
            self.operations += 1;
            match op {
                '/' | '÷' => value /= next,
                '%' => value %= next,
                _ => value *= next,
            }
        }
        Some(value)
    }

    fn signed(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let value = match self.eat(&['-', '−', '+']) {
            Some('+') => self.signed(),
            Some(_) => self.signed().map(|v| -v),
            None => self.power(),
        };
        self.depth -= 1;
        value
    }

    /// Right-associative, binding tighter than a leading minus.
    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if self.eat(&['^']).is_some() {
            let exponent = self.signed()?;
            self.operations += 1;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    fn group(&mut self) -> Option<f64> {
        self.eat(&['('])?;
        let value = self.sum()?;
        self.eat(&[')'])?;
        Some(value)
    }

    fn atom(&mut self) -> Option<f64> {
        let first = self.peek()?;
        if first == '(' {
            return self.group();
        }
        if first.is_ascii_digit() || first == '.' {
            let end = self
                .rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(self.rest.len());
            let (number, rest) = self.rest.split_at(end);
            self.rest = rest;
            return number.parse().ok();
        }
        let end = self
            .rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        let constant = match name {
            "pi" | "π" => Some(std::f64::consts::PI),
            "e" => Some(std::f64::consts::E),
            _ => None,
        };
        if constant.is_some() {
            return constant;
        }
        let function: fn(f64) -> f64 = match name {
            "sqrt" => f64::sqrt,
            "abs" => f64::abs,
            "ln" => f64::ln,
            "log" => f64::log10,
            "sin" => f64::sin,
            "cos" => f64::cos,
            "tan" => f64::tan,
            "round" => f64::round,
            _ => return None,
        };
        self.operations += 1;
        self.group().map(function)
    }
}

/// A finished calculation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Answer {
    pub value: f64,
    /// `false` when the input was only a number or a constant.
    pub computed: bool,
}

/// Evaluate `input`, or `None` if it is not a complete, finite expression.
pub(crate) fn evaluate(input: &str) -> Option<Answer> {
    let mut parser = Parser {
        rest: input,
        depth: 0,
        operations: 0,
    };
    let value = parser.sum()?;
    if parser.peek().is_some() || !value.is_finite() {
        return None;
    }
    Some(Answer {
        value,
        computed: parser.operations > 0,
    })
}

/// Up to ten significant digits, without trailing zeros.
pub(crate) fn format(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let magnitude = value.abs().log10().floor();
    if !(-7.0..15.0).contains(&magnitude) {
        return format!("{value:e}");
    }
    let decimals = (9.0 - magnitude).clamp(0.0, 12.0) as usize;
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(input: &str) -> Option<String> {
        evaluate(input).map(|a| format(a.value))
    }

    #[test]
    fn precedence_signs_and_functions() {
        for (input, expected) in [
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("10 % 4", "2"),
            ("7 / 2", "3.5"),
            ("0.1+0.2", "0.3"),
            ("1/3", "0.3333333333"),
            ("sqrt(16) x 2", "8"),
            ("2*pi", "6.283185307"),
        ] {
            assert_eq!(result(input).as_deref(), Some(expected), "{input}");
        }
    }

    #[test]
    fn incomplete_and_impossible_input_gives_nothing() {
        let deep = "(".repeat(10_000);
        for input in ["", "2+", "1/0", "sqrt(-1)", "firefox", "2 3", "(1", &deep] {
            assert_eq!(result(input), None, "{input:.20}");
        }
        assert_eq!(result(&"-".repeat(10_000)), None);
    }

    #[test]
    fn a_bare_number_is_not_a_computation() {
        assert!(!evaluate("42").expect("number").computed);
        assert!(evaluate("42+0").expect("sum").computed);
    }
}
