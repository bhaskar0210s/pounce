//! The calculator: what macOS Calculator does, typed into the search line. Arithmetic in the usual
//! order (brackets, powers, × ÷, + −), percentages, powers and roots, factorials, logarithms, and
//! trigonometry in degrees like Calculator (radians when the angle is written with π, or with
//! "rad").

use alloc::string::String;
use alloc::vec::Vec;
use core::f64::consts::{E, PI};

use crate::os::{
    acos, acosh, asin, asinh, atan, atanh, cbrt, ceil, cos, cosh, exp, fabs, floor, fmod, log, log2, log10, pow, round,
    sin, sinh, snprintf, sqrt, tanh, tgamma,
};
use crate::text::{fold, is_space};

/// The value of `text` when it is a calculation. None for anything else: words, a lone number,
/// numbers side by side (an address like 192.168.1.1), a mistake, or a result that isn't a finite
/// number (1/0, tan 90). `decimal` is the decimal separator where the user lives; "." works
/// everywhere.
pub fn evaluate(text: &str, decimal: char) -> Option<f64> {
    let value = Parser::new(text, decimal as u32).run()?;
    if !value.is_finite() {
        return None;
    }
    Some(if value == 0.0 { 0.0 } else { value }) // no "-0"
}

/// The result as plain digits: "." as the decimal point, no grouping, at most ten decimals and
/// about fifteen significant digits. Very large and small numbers use an exponent (1.5e20,
/// 1.862645149e-9), so that small results keep their digits.
pub fn format(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return String::from(if value.is_nan() {
            "NaN"
        } else if value == 0.0 {
            "0"
        } else if value > 0.0 {
            "∞"
        } else {
            "-∞"
        });
    }
    let magnitude = fabs(value);
    if magnitude >= 1e15 || magnitude < 1e-4 {
        let text = printf(c"%.9e", 9, value); // like 1.234500000e+20
        let Some(e) = text.find('e') else { return text };
        let mut mantissa = String::from(&text[..e]);
        trim_zeros(&mut mantissa);
        let exponent = &text[e + 1..];
        let negative = exponent.starts_with('-');
        let digits = exponent.trim_start_matches(['+', '-', '0']);
        let mut out = mantissa;
        out.push('e');
        if negative {
            out.push('-');
        }
        out.push_str(if digits.is_empty() { "0" } else { digits });
        return out;
    }
    let digits_before_point = floor(log10(magnitude)) as i64 + 1;
    let decimals = (15 - digits_before_point).min(10).max(0);
    let mut text = printf(c"%.*f", decimals as i32, value);
    trim_zeros(&mut text);
    if text == "-0" { String::from("0") } else { text }
}

/// Splits a formatted result into its sign, its whole part and the rest, for showing it with digit
/// grouping.
pub fn parts(formatted: &str) -> (&str, &str, &str) {
    let (sign, text) = match formatted.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", formatted),
    };
    let end = text.find(['.', 'e']).unwrap_or(text.len());
    (sign, &text[..end], &text[end..])
}

fn trim_zeros(text: &mut String) {
    if !text.contains('.') {
        return;
    }
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
}

/// `value` formatted by the C library: `format` takes a precision (`%.*f`) or has it built in.
fn printf(format: &core::ffi::CStr, precision: i32, value: f64) -> String {
    let mut buffer = [0u8; 64];
    unsafe {
        if format == c"%.*f" {
            snprintf(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), precision, value);
        } else {
            snprintf(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), value);
        }
    }
    let length = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..length]).into_owned()
}

#[derive(Clone, PartialEq)]
enum Token {
    Number(f64),
    Name(String),     // functions, constants and the words mod, of, rad, deg
    Op(u32),          // + - * / ^ ( ) % ! ° √ ,
    Superscript(f64), // ² ³ ⁻¹ …: a power written up high
    End,
}

impl Token {
    fn is_op(&self, c: u32) -> bool {
        *self == Token::Op(c)
    }

    fn is_name(&self, name: &str) -> bool {
        matches!(self, Token::Name(n) if n == name)
    }
}

const DEGREE: f64 = PI / 180.0;

/// A sine or cosine this close to zero is rounding error in the angle itself (π can't be stored
/// exactly), so it is zero: cos 90° is 0, not 6e-17, while sin(1e-13 rad) stays 1e-13.
fn is_zero(value: f64, angle: f64) -> bool {
    fabs(value) <= fabs(angle) * 8.0 * f64::EPSILON
}

fn trig(value: f64, angle: f64) -> f64 {
    if is_zero(value, angle) { 0.0 } else { value }
}

fn superscript_digit(c: u32) -> Option<u32> {
    match c {
        0x2070 => Some(0),
        0xB9 => Some(1),
        0xB2 => Some(2),
        0xB3 => Some(3),
        0x2074..=0x2079 => Some(c - 0x2070),
        _ => None,
    }
}

fn is_digit(c: Option<u32>) -> bool {
    c.is_some_and(|c| (0x30..=0x39).contains(&c))
}

fn hex_value(c: u32) -> Option<u32> {
    match c {
        0x30..=0x39 => Some(c - 0x30),
        0x61..=0x66 => Some(c - 0x61 + 10),
        0x41..=0x46 => Some(c - 0x41 + 10),
        _ => None,
    }
}

fn is_letter(c: Option<u32>) -> bool {
    c.is_some_and(|c| (0x61..=0x7A).contains(&c) || (0x41..=0x5A).contains(&c) || c == 0x3C0 || c == 0x3C4) // π τ
}

fn constant(name: &str) -> Option<f64> {
    match name {
        "pi" | "π" => Some(PI),
        "tau" | "τ" => Some(2.0 * PI),
        "e" => Some(E),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Function {
    Sin,
    Cos,
    Tan,
    Sec,
    Csc,
    Cot,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Sqrt,
    Cbrt,
    Root,
    Ln,
    Log,
    Log2,
    Exp,
    Abs,
    Floor,
    Ceil,
    Round,
}

fn function(name: &str) -> Option<Function> {
    use Function::*;
    Some(match name {
        "sin" => Sin,
        "cos" => Cos,
        "tan" => Tan,
        "sec" => Sec,
        "csc" | "cosec" => Csc,
        "cot" => Cot,
        "asin" | "arcsin" => Asin,
        "acos" | "arccos" => Acos,
        "atan" | "arctan" => Atan,
        "sinh" => Sinh,
        "cosh" => Cosh,
        "tanh" => Tanh,
        "asinh" | "arsinh" => Asinh,
        "acosh" | "arcosh" => Acosh,
        "atanh" | "artanh" => Atanh,
        "sqrt" => Sqrt,
        "cbrt" => Cbrt,
        "root" | "nthroot" => Root,
        "ln" => Ln,
        "log" | "log10" => Log,
        "log2" => Log2,
        "exp" => Exp,
        "abs" => Abs,
        "floor" => Floor,
        "ceil" => Ceil,
        "round" => Round,
        _ => return None,
    })
}

/// Whether a token can end an operand, so that an "x" after it means times (3x4, (1+2) x 5).
fn ends_operand(token: &Token) -> bool {
    match token {
        Token::Number(_) | Token::Superscript(_) => true,
        Token::Name(name) => constant(name).is_some(),
        Token::Op(c) => *c == 0x29 || *c == 0x25 || *c == 0x21 || *c == 0xB0,
        Token::End => false,
    }
}

struct Parser {
    scalars: Vec<u32>,
    i: usize,
    decimal: u32, // the local decimal separator ("." works too)
    token: Token,
    operations: usize, // operators, functions and constants seen: a lone number is not a calculation
    digits: bool,
    calls: usize,          // functions applied: cos(pi) is a calculation even without digits
    pi_uses: usize,        // π and τ seen so far: an angle written with them is in radians
    unit_marks: usize,     // °, deg and rad seen so far: an angle that says its own unit
    argument_depth: usize, // inside a function's brackets, commas separate arguments
}

type Value = Option<(f64, bool)>; // a value, and whether it was a lone percentage (such as 10%)

impl Parser {
    fn new(text: &str, decimal: u32) -> Parser {
        Parser {
            scalars: text.chars().map(|c| c as u32).collect(),
            i: 0,
            decimal,
            token: Token::End,
            operations: 0,
            digits: false,
            calls: 0,
            pi_uses: 0,
            unit_marks: 0,
            argument_depth: 0,
        }
    }

    fn comma_decimal(&self) -> bool {
        self.decimal == 0x2C
    }

    fn is_point(&self, c: Option<u32>) -> bool {
        c == Some(0x2E) || c == Some(self.decimal)
    }

    fn run(&mut self) -> Option<f64> {
        if self.scalars.len() > 500 || !self.advance() {
            return None;
        }
        let value = self.expression(0)?;
        if self.token != Token::End || !(self.digits || self.calls > 0) || self.operations == 0 {
            return None;
        }
        Some(value)
    }

    // Tokens

    fn peek(&self, offset: usize) -> Option<u32> {
        self.scalars.get(self.i + offset).copied()
    }

    /// Reads the next token. False on a character that has no place in a calculation.
    fn advance(&mut self) -> bool {
        let previous = core::mem::replace(&mut self.token, Token::End);
        while self.peek(0).is_some_and(is_space) {
            self.i += 1;
        }
        let Some(c) = self.peek(0) else {
            self.token = Token::End;
            return true;
        };
        if is_digit(Some(c)) || (self.is_point(Some(c)) && is_digit(self.peek(1))) {
            return self.read_number();
        }
        if superscript_digit(c).is_some() || c == 0x207B || c == 0x207A {
            // ⁻ ⁺
            let mut negative = false;
            let mut value = 0.0;
            let mut any = false;
            while let Some(c) = self.peek(0) {
                if let Some(digit) = superscript_digit(c) {
                    value = value * 10.0 + digit as f64;
                    any = true;
                } else if (c == 0x207B || c == 0x207A) && !any {
                    if c == 0x207B {
                        negative = !negative;
                    }
                } else {
                    break;
                }
                self.i += 1;
            }
            if !any {
                return false;
            }
            self.token = Token::Superscript(if negative { -value } else { value });
            return true;
        }
        if is_letter(Some(c)) {
            if (c == 0x78 || c == 0x58) && ends_operand(&previous) && !is_letter(self.peek(1)) {
                // 3x4: times
                self.i += 1;
                self.token = Token::Op(0x2A);
                return true;
            }
            let mut name = String::new();
            while let Some(c) = self.peek(0) {
                if !is_letter(Some(c)) {
                    break;
                }
                name.push(char::from_u32(fold(c)).unwrap_or('\u{FFFD}'));
                self.i += 1;
            }
            // log2 8 and log10(100) name their base; otherwise digits after a name are its number
            // (sin30, log100).
            if name == "log" {
                if self.peek(0) == Some(0x32) && !is_digit(self.peek(1)) && !self.is_point(self.peek(1)) {
                    name = String::from("log2");
                    self.i += 1;
                } else if self.peek(0) == Some(0x31)
                    && self.peek(1) == Some(0x30)
                    && !is_digit(self.peek(2))
                    && !self.is_point(self.peek(2))
                {
                    name = String::from("log10");
                    self.i += 2;
                }
            }
            self.token = Token::Name(name);
            return true;
        }
        self.i += 1;
        self.token = Token::Op(match c {
            0x2B => 0x2B,                   // +
            0x2D | 0x2212 | 0x2013 => 0x2D, // - − –
            0x2A => {
                // * or **
                if self.peek(0) == Some(0x2A) {
                    self.i += 1;
                    0x5E
                } else {
                    0x2A
                }
            }
            0xD7 | 0x22C5 | 0xB7 | 0x2219 => 0x2A,      // × ⋅ · ∙
            0x2F | 0xF7 | 0x2215 | 0x2236 => 0x2F,      // / ÷ ∕ ∶
            0x5E => 0x5E,                               // ^
            0x28 | 0x29 | 0x25 | 0x21 | 0xB0 | 0x221A => c, // ( ) % ! ° √
            0x5B => 0x28,                               // [ as (
            0x5D => 0x29,                               // ] as )
            0x2C | 0x3B if self.argument_depth > 0 => 0x2C, // , ; between a function's arguments
            _ => return false,
        });
        true
    }

    /// Digits with an optional decimal part and exponent. In "2e" or "2e+x" the e is Euler's
    /// number, not an exponent. Thousands are grouped with "," ("1,000") where "." is the decimal
    /// point, and with "." ("1.234,5") where "," is, when exactly three digits follow; between a
    /// function's arguments a comma separates them instead. 0x1F is hexadecimal.
    fn read_number(&mut self) -> bool {
        if self.peek(0) == Some(0x30)
            && (self.peek(1) == Some(0x78) || self.peek(1) == Some(0x58))
            && self.peek(2).is_some_and(|c| hex_value(c).is_some())
        {
            self.i += 2;
            let mut value = 0.0;
            while let Some(digit) = self.peek(0).and_then(hex_value) {
                value = value * 16.0 + digit as f64;
                self.i += 1;
            }
            self.digits = true;
            self.token = Token::Number(value);
            return true;
        }
        let mut text = String::new();
        let mut saw_point = false;
        let grouping = if self.comma_decimal() { 0x2E } else { 0x2C };
        while let Some(c) = self.peek(0) {
            let three_digits_follow = is_digit(self.peek(1))
                && is_digit(self.peek(2))
                && is_digit(self.peek(3))
                && !is_digit(self.peek(4));
            if is_digit(Some(c)) {
                text.push(c as u8 as char);
                self.i += 1;
            } else if c == grouping
                && !saw_point
                && !text.is_empty()
                && three_digits_follow
                && (self.comma_decimal() || self.argument_depth == 0)
            {
                self.i += 1; // a thousands separator
            } else if self.is_point(Some(c))
                && !saw_point
                && is_digit(self.peek(1))
                && !(c == 0x2C && self.argument_depth > 0 && !self.comma_decimal())
            {
                saw_point = true;
                text.push('.');
                self.i += 1;
            } else if self.is_point(Some(c)) && !saw_point && !is_digit(self.peek(1)) && c != 0x2C {
                self.i += 1; // "5." is 5
                saw_point = true;
            } else {
                break;
            }
        }
        let sign = |c: Option<u32>| c == Some(0x2B) || c == Some(0x2D);
        if (self.peek(0) == Some(0x65) || self.peek(0) == Some(0x45))
            && (is_digit(self.peek(1)) || (sign(self.peek(1)) && is_digit(self.peek(2))))
        {
            text.push('e');
            self.i += 1;
            if let Some(c) = self.peek(0).filter(|&c| sign(Some(c))) {
                text.push(c as u8 as char);
                self.i += 1;
            }
            while let Some(c) = self.peek(0).filter(|&c| is_digit(Some(c))) {
                text.push(c as u8 as char);
                self.i += 1;
            }
        }
        let Ok(value) = text.parse::<f64>() else { return false };
        self.digits = true;
        self.token = Token::Number(value);
        true
    }

    // Grammar
    //   expression := term (("+" | "-") term)*                      a + b% means a + a·b/100, as on a calculator
    //   term       := signed (("*" | "/" | "mod" | "of" | nothing) signed)*    "2pi" and "3(1+2)" multiply
    //   signed     := ("+" | "-") signed | power
    //   power      := postfix ("^" signed)?                          right-associative; -2^2 is -4
    //   postfix    := primary ("%" | "!" | "°" | "deg" | "rad" | ² ³ …)*
    //   primary    := number | constant | function | "(" expression ")" | "√" postfix
    //   function   := name "(" expression ("," expression)? ")" | name power

    fn expression(&mut self, depth: usize) -> Option<f64> {
        if depth >= 64 {
            return None;
        }
        let (mut value, _) = self.term(depth)?;
        while let Token::Op(c @ (0x2B | 0x2D)) = self.token {
            self.operations += 1;
            if !self.advance() {
                return None;
            }
            let (right, percent) = self.term(depth)?;
            let amount = if percent { value * right } else { right };
            value = if c == 0x2B { value + amount } else { value - amount };
        }
        Some(value)
    }

    /// The term's value, and whether it was a lone percentage (such as 10%), for a + b%.
    fn term(&mut self, depth: usize) -> Value {
        let (mut value, mut percent) = self.signed(depth)?;
        loop {
            if let Token::Op(c @ (0x2A | 0x2F)) = self.token {
                self.operations += 1;
                if !self.advance() {
                    return None;
                }
                let (right, _) = self.signed(depth)?;
                value = if c == 0x2A { value * right } else { value / right };
            } else if self.token.is_name("mod") {
                self.operations += 1;
                if !self.advance() {
                    return None;
                }
                let (right, _) = self.signed(depth)?;
                value = value - right * floor(value / right); // the remainder takes the divisor's sign
            } else if self.token.is_name("of") {
                // 20% of 150
                self.operations += 1;
                if !self.advance() {
                    return None;
                }
                let (right, _) = self.signed(depth)?;
                value *= right;
            } else if self.starts_operand() {
                self.operations += 1; // implicit multiplication
                let (right, _) = self.signed(depth)?;
                value *= right;
            } else {
                return Some((value, percent));
            }
            percent = false;
        }
    }

    /// What can follow an operand to multiply it without a sign: 2pi, 3(1+2), 2√9, 2 sin 30. Not
    /// another number: numbers side by side are an address, a phone number or a typo
    /// (192.168.1.1, 555 1234), not a product.
    fn starts_operand(&self) -> bool {
        match &self.token {
            Token::Number(_) => false,
            Token::Name(name) => !["mod", "of", "rad", "deg", "degrees", "radians"].contains(&name.as_str()),
            Token::Op(c) => *c == 0x28 || *c == 0x221A,
            Token::Superscript(_) | Token::End => false,
        }
    }

    fn signed(&mut self, depth: usize) -> Value {
        if let Token::Op(c @ (0x2B | 0x2D)) = self.token {
            if depth >= 64 || !self.advance() {
                return None;
            }
            let (value, percent) = self.signed(depth + 1)?;
            return Some((if c == 0x2D { -value } else { value }, percent));
        }
        self.power(depth)
    }

    fn power(&mut self, depth: usize) -> Value {
        let (base, percent) = self.postfix(depth)?;
        if !self.token.is_op(0x5E) {
            return Some((base, percent));
        }
        self.operations += 1;
        if depth >= 64 || !self.advance() {
            return None;
        }
        let (exponent, _) = self.signed(depth + 1)?;
        Some((pow(base, exponent), false))
    }

    fn postfix(&mut self, depth: usize) -> Value {
        let mut value = self.primary(depth)?;
        let mut percent = false;
        loop {
            match &self.token {
                Token::Op(0x25) => {
                    value /= 100.0;
                    percent = true;
                }
                Token::Op(0x21) => {
                    value = factorial(value)?;
                    percent = false;
                }
                Token::Op(0xB0) => {
                    value *= DEGREE;
                    self.unit_marks += 1;
                    percent = false;
                }
                Token::Name(name) if name == "deg" || name == "degrees" => {
                    value *= DEGREE;
                    self.unit_marks += 1;
                    percent = false;
                }
                Token::Name(name) if name == "rad" || name == "radians" => {
                    self.unit_marks += 1;
                }
                Token::Superscript(exponent) => {
                    value = pow(value, *exponent);
                    percent = false;
                }
                _ => return Some((value, percent)),
            }
            self.operations += 1;
            if !self.advance() {
                return None;
            }
        }
    }

    fn primary(&mut self, depth: usize) -> Option<f64> {
        if depth >= 64 {
            return None;
        }
        match &self.token {
            Token::Number(value) => {
                let value = *value;
                if !self.advance() {
                    return None;
                }
                Some(value)
            }
            Token::Op(0x28) => {
                // A missing ")" at the very end is fine: "(2+3" is already 5 while it is being
                // typed.
                if !self.advance() {
                    return None;
                }
                let value = self.expression(depth + 1)?;
                if self.token.is_op(0x29) {
                    if !self.advance() {
                        return None;
                    }
                } else if self.token != Token::End {
                    return None;
                }
                Some(value)
            }
            Token::Op(0x221A) => {
                self.operations += 1;
                if !self.advance() {
                    return None;
                }
                let (value, _) = self.postfix(depth + 1)?;
                Some(sqrt(value))
            }
            Token::Name(name) => {
                let name = name.clone();
                if let Some(constant) = constant(&name) {
                    self.operations += 1;
                    if name == "pi" || name == "π" || name == "tau" || name == "τ" {
                        self.pi_uses += 1;
                    }
                    if !self.advance() {
                        return None;
                    }
                    return Some(constant);
                }
                let kind = function(&name)?;
                self.operations += 1;
                let (pi_before, units_before) = (self.pi_uses, self.unit_marks);
                if !self.advance() {
                    return None;
                }
                let arguments = self.operands(depth + 1)?;
                self.calls += 1;
                // An angle is in degrees, as in Calculator, unless it is written with π or says
                // its unit (30°, 1 rad).
                let radians = self.pi_uses > pi_before || self.unit_marks > units_before;
                apply(kind, &arguments, radians)
            }
            _ => None,
        }
    }

    /// A function's operands: everything in the brackets right after its name, sin(30) or
    /// log(8, 2), so that a power after them applies to the result (sin(30)^2); or, without
    /// brackets, the operand that follows, where powers bind tighter (sqrt 2^2 is 2, sin30 is
    /// sin 30).
    fn operands(&mut self, depth: usize) -> Option<Vec<f64>> {
        if depth >= 64 {
            return None;
        }
        if !self.token.is_op(0x28) {
            // sin 2pi is the sine of 2π: a constant right after the number belongs to the operand.
            let (mut value, _) = self.power(depth)?;
            while matches!(&self.token, Token::Name(name) if constant(name).is_some()) {
                self.operations += 1;
                let (factor, _) = self.power(depth)?;
                value *= factor;
            }
            return Some(alloc::vec![value]);
        }
        self.argument_depth += 1;
        let mut values = Vec::new();
        if !self.advance() {
            return None;
        }
        loop {
            let value = self.expression(depth + 1)?;
            values.push(value);
            if !self.token.is_op(0x2C) || values.len() >= 2 {
                break;
            }
            if !self.advance() {
                return None;
            }
        }
        self.argument_depth -= 1;
        if self.token.is_op(0x29) {
            if !self.advance() {
                return None;
            }
        } else if self.token != Token::End {
            return None;
        }
        Some(values)
    }
}

fn apply(kind: Function, arguments: &[f64], angle_in_radians: bool) -> Option<f64> {
    use Function::*;
    let x = arguments[0];
    if arguments.len() == 2 {
        let y = arguments[1];
        return match kind {
            // log(8, 2): the logarithm of 8 to base 2
            Log => (x > 0.0 && y > 0.0 && y != 1.0).then(|| log(x) / log(y)),
            Root => nth_root(x, y), // root(27, 3): the cube root of 27
            _ => None,
        };
    }
    let angle = if angle_in_radians { x } else { x * DEGREE };
    Some(match kind {
        Sin => trig(sin(angle), angle),
        Cos => trig(cos(angle), angle),
        Tan => {
            let c = trig(cos(angle), angle);
            if c == 0.0 {
                return None;
            }
            trig(sin(angle), angle) / c
        }
        Sec => {
            let c = trig(cos(angle), angle);
            if c == 0.0 {
                return None;
            }
            1.0 / c
        }
        Csc => {
            let s = trig(sin(angle), angle);
            if s == 0.0 {
                return None;
            }
            1.0 / s
        }
        Cot => {
            let s = trig(sin(angle), angle);
            if s == 0.0 {
                return None;
            }
            trig(cos(angle), angle) / s
        }
        Asin => asin(x) / DEGREE, // angles come back in degrees, as in Calculator
        Acos => acos(x) / DEGREE,
        Atan => atan(x) / DEGREE,
        Sinh => sinh(x),
        Cosh => cosh(x),
        Tanh => tanh(x),
        Asinh => asinh(x),
        Acosh => acosh(x),
        Atanh => atanh(x),
        Sqrt => sqrt(x),
        Cbrt => cbrt(x),
        Root => sqrt(x),
        Ln => log(x),
        Log => log10(x),
        Log2 => log2(x),
        Exp => exp(x),
        Abs => fabs(x),
        Floor => floor(x),
        Ceil => ceil(x),
        Round => round(x),
    })
}

fn nth_root(x: f64, n: f64) -> Option<f64> {
    if n == 0.0 {
        return None;
    }
    // An odd root of a negative number is real: root(-8, 3) is -2.
    if x < 0.0 && n == round(n) && fabs(fmod(n, 2.0)) == 1.0 {
        return Some(-pow(-x, 1.0 / n));
    }
    Some(pow(x, 1.0 / n))
}

/// n! for whole numbers, and the gamma function for the rest (2.5! is about 3.32), as in
/// Calculator.
fn factorial(value: f64) -> Option<f64> {
    if value == round(value) {
        if !(0.0..=170.0).contains(&value) {
            return None;
        }
        let mut result = 1.0;
        let mut k = 2.0;
        while k <= value {
            result *= k;
            k += 1.0;
        }
        return Some(result);
    }
    Some(tgamma(value + 1.0))
}
