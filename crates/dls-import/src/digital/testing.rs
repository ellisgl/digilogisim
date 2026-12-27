//! The tests in Digital's circuits: a line with the names of the signals,
//! then rows with a value for each, some of them made by loops and
//! expressions. Here they are worked out to plain rows.

use std::collections::HashMap;

/// The most rows to make of one test.
pub const MOST_ROWS: usize = 4096;

/// The most steps to work through for them, so that a loop without rows
/// comes to an end.
const MOST_STEPS: usize = 1 << 20;

/// How deep brackets and loops may be in each other.
const MOST_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Number(i64),
    /// `X`: an output that is not checked, or an input tried both ways.
    Any,
    /// `Z`: not driven.
    Open,
    /// `C`: a pulse.
    Clock,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub names: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// True if there would be more rows than [`MOST_ROWS`].
    pub cut: bool,
}

/// Works out a test, or says why it cannot be.
pub fn table(text: &str) -> Result<Table, String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = text.split('\n').map(|l| l.split('#').next().unwrap_or(""));
    let mut names = Vec::new();
    for line in lines.by_ref() {
        names.extend(line.split_whitespace().map(String::from));
        if !names.is_empty() {
            break;
        }
    }
    if names.is_empty() {
        return Err("it is empty".into());
    }
    let tokens = tokens(lines)?;
    let mut parser = Parser { tokens, at: 0, depth: 0 };
    let program = parser.statements(None)?;
    let mut run = Run {
        table: Table { names, ..Table::default() },
        scopes: vec![HashMap::new()],
        steps: 0,
        random: SEED,
    };
    match run.all(&program) {
        Ok(()) => {}
        Err(Stop::Cut) => run.table.cut = true,
        Err(Stop::Wrong(why)) => return Err(why),
    }
    Ok(run.table)
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Name(String),
    Number(i64),
    Sign(&'static str),
    Line,
}

/// Longer ones first.
const SIGNS: [&str; 22] = [
    "<<", ">>", "<=", ">=", "!=", "(", ")", ";", ",", "&", "|", "^", "+", "-", "*", "/", "%", "<", ">", "=",
    "~", "!",
];

fn tokens<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    for line in lines {
        let mut rest = line.trim_start();
        while let Some(first) = rest.chars().next() {
            let length = |of: &dyn Fn(char) -> bool| rest.find(|c| !of(c)).unwrap_or(rest.len());
            let used = if first.is_ascii_digit() {
                let n = length(&|c| c.is_ascii_hexdigit() || matches!(c, 'x' | 'X' | ':' | '.'));
                tokens.push(Token::Number(number(&rest[..n])?));
                n
            } else if first.is_ascii_alphabetic() || first == '_' {
                let n = length(&|c| c.is_ascii_alphanumeric() || c == '_');
                tokens.push(Token::Name(rest[..n].into()));
                n
            } else if let Some(sign) = SIGNS.iter().find(|s| rest.starts_with(**s)) {
                tokens.push(Token::Sign(sign));
                sign.len()
            } else {
                return Err(format!("{first:?} is not expected in it"));
            };
            rest = rest[used..].trim_start();
        }
        tokens.push(Token::Line);
    }
    Ok(tokens)
}

/// `12`, `0x1f`, `0b101`, `017` in octal, `1.5:4` with four bits after
/// the point, or `1.5` for the bits of a float (`1.5d`: a double).
fn number(text: &str) -> Result<i64, String> {
    let read = || -> Option<i64> {
        if let Some((value, bits)) = text.split_once(':') {
            let bits: u32 = bits.parse().ok().filter(|b| *b < 63)?;
            return Some((value.parse::<f64>().ok()? * (1i64 << bits) as f64).round() as i64);
        }
        if text.contains('.') {
            return Some(match text.strip_suffix(['d', 'D']) {
                Some(double) => double.parse::<f64>().ok()?.to_bits() as i64,
                None => i64::from(text.parse::<f32>().ok()?.to_bits() as i32),
            });
        }
        let digits = text.trim_start_matches('0');
        let (digits, radix) = match digits.as_bytes().first() {
            None => return Some(0),
            Some(_) if digits.len() == text.len() => (digits, 10),
            Some(b'x' | b'X') => (&digits[1..], 16),
            Some(b'b' | b'B') => (&digits[1..], 2),
            Some(_) => (digits, 8),
        };
        u64::from_str_radix(digits, radix).ok().map(|n| n as i64)
    };
    read().ok_or_else(|| format!("{text:?} is not a number"))
}

#[derive(Debug)]
enum Expression {
    Number(i64),
    Variable(String),
    /// A sign before its operand.
    Not(&'static str, Box<Expression>),
    Two(&'static str, Box<Expression>, Box<Expression>),
    Call(Function, Vec<Expression>),
}

#[derive(Clone, Copy, Debug)]
enum Function {
    SignExtend,
    Random,
    IfElse,
}

#[derive(Debug)]
enum Value {
    Cell(Cell),
    Expression(Expression),
    /// The bits of a value, the highest first, each a cell.
    Bits(Expression, Expression),
}

#[derive(Debug)]
enum Statement {
    Row(Vec<Value>),
    Let(String, Expression),
    Loop(String, Expression, Vec<Statement>),
    While(Expression, Vec<Statement>),
    ResetRandom,
}

/// Those that bind least first.
const PRECEDENCE: [&[&str]; 8] = [
    &["|"],
    &["^"],
    &["&"],
    &["=", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        self.at += 1;
        self.tokens.get(self.at - 1).cloned()
    }

    fn unexpected<T>(&self, token: Option<Token>) -> Result<T, String> {
        Err(match token {
            Some(Token::Name(n)) => format!("{n:?} is not expected where it is in it"),
            Some(Token::Number(n)) => format!("{n} is not expected where it is in it"),
            Some(Token::Sign(s)) => format!("{s:?} is not expected where it is in it"),
            Some(Token::Line) | None => "a line in it is not complete".into(),
        })
    }

    fn take(&mut self, sign: &'static str) -> bool {
        let found = self.peek() == Some(&Token::Sign(sign));
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, sign: &'static str) -> Result<(), String> {
        if self.take(sign) {
            return Ok(());
        }
        let token = self.next();
        self.unexpected(token)
    }

    fn name(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Token::Name(n)) => Ok(n),
            other => self.unexpected(other),
        }
    }

    fn deeper<T>(&mut self, of: impl FnOnce(&mut Parser) -> Result<T, String>) -> Result<T, String> {
        if self.depth == MOST_DEPTH {
            return Err("it is nested too deeply".into());
        }
        self.depth += 1;
        let result = of(self);
        self.depth -= 1;
        result
    }

    /// Up to `end` and the word given, or to the end of the text.
    fn statements(&mut self, end: Option<&str>) -> Result<Vec<Statement>, String> {
        let mut list = Vec::new();
        loop {
            let word = match self.peek() {
                None if end.is_none() => return Ok(list),
                None => return Err(format!("\"end {}\" is missing", end.unwrap_or(""))),
                Some(Token::Line) => {
                    self.at += 1;
                    continue;
                }
                Some(Token::Name(word)) => word.clone(),
                Some(_) => String::new(),
            };
            let start = self.at;
            self.at += 1;
            match word.as_str() {
                "end" => {
                    let of = self.next();
                    if end.is_some_and(|e| of == Some(Token::Name(e.into()))) {
                        return Ok(list);
                    }
                    return self.unexpected(of);
                }
                "let" => {
                    let name = self.name()?;
                    self.expect("=")?;
                    list.push(Statement::Let(name, self.expression()?));
                    self.expect(";")?;
                }
                "resetRandom" => {
                    self.expect(";")?;
                    list.push(Statement::ResetRandom);
                }
                "repeat" => {
                    self.expect("(")?;
                    let count = self.expression()?;
                    self.expect(")")?;
                    let row = self.row()?;
                    list.push(Statement::Loop("n".into(), count, vec![row]));
                }
                "loop" => {
                    self.expect("(")?;
                    let name = self.name()?;
                    self.expect(",")?;
                    let count = self.expression()?;
                    self.expect(")")?;
                    let inner = self.deeper(|p| p.statements(Some("loop")))?;
                    list.push(Statement::Loop(name, count, inner));
                }
                "while" => {
                    self.expect("(")?;
                    let condition = self.expression()?;
                    self.expect(")")?;
                    let inner = self.deeper(|p| p.statements(Some("while")))?;
                    list.push(Statement::While(condition, inner));
                }
                "program" => return Err("it loads a program into a memory".into()),
                "memory" => return Err("it sets what is in a memory".into()),
                "init" => return Err("it sets what the circuit starts with".into()),
                "declare" => return Err("it checks a value that is worked out from others".into()),
                _ => {
                    self.at = start;
                    let row = self.row()?;
                    list.push(row);
                }
            }
        }
    }

    fn row(&mut self) -> Result<Statement, String> {
        let mut values = Vec::new();
        loop {
            values.push(match self.next() {
                None | Some(Token::Line) => return Ok(Statement::Row(values)),
                Some(Token::Number(n)) => Value::Cell(Cell::Number(n)),
                Some(Token::Sign("(")) => {
                    let value = self.expression()?;
                    self.expect(")")?;
                    Value::Expression(value)
                }
                Some(Token::Name(name)) => match name.as_str() {
                    "x" | "X" => Value::Cell(Cell::Any),
                    "z" | "Z" => Value::Cell(Cell::Open),
                    "c" | "C" => Value::Cell(Cell::Clock),
                    "bits" => {
                        self.expect("(")?;
                        let count = self.expression()?;
                        self.expect(",")?;
                        let value = self.expression()?;
                        self.expect(")")?;
                        Value::Bits(count, value)
                    }
                    _ => return self.unexpected(Some(Token::Name(name))),
                },
                other => return self.unexpected(other),
            });
        }
    }

    fn expression(&mut self) -> Result<Expression, String> {
        self.deeper(|p| p.binary(0))
    }

    fn binary(&mut self, level: usize) -> Result<Expression, String> {
        let Some(signs) = PRECEDENCE.get(level) else { return self.operand() };
        let mut left = self.binary(level + 1)?;
        while let Some(&Token::Sign(sign)) = self.peek()
            && signs.contains(&sign)
        {
            self.at += 1;
            left = Expression::Two(sign, Box::new(left), Box::new(self.binary(level + 1)?));
        }
        Ok(left)
    }

    fn operand(&mut self) -> Result<Expression, String> {
        match self.next() {
            Some(Token::Number(n)) => Ok(Expression::Number(n)),
            Some(Token::Sign(sign @ ("-" | "~" | "!"))) => {
                Ok(Expression::Not(sign, Box::new(self.deeper(Parser::operand)?)))
            }
            Some(Token::Sign("(")) => {
                let inner = self.expression()?;
                self.expect(")")?;
                Ok(inner)
            }
            Some(Token::Name(name)) if self.take("(") => {
                let mut values = vec![self.expression()?];
                while self.take(",") {
                    values.push(self.expression()?);
                }
                self.expect(")")?;
                let function = match (name.as_str(), values.len()) {
                    ("signExt", 2) => Function::SignExtend,
                    ("random", 1) => Function::Random,
                    ("ite", 3) => Function::IfElse,
                    _ => return Err(format!("there is no {name:?} here with {} values", values.len())),
                };
                Ok(Expression::Call(function, values))
            }
            Some(Token::Name(name)) => Ok(Expression::Variable(name)),
            other => self.unexpected(other),
        }
    }
}

/// Why no more rows are made.
enum Stop {
    /// There are too many.
    Cut,
    Wrong(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop::Wrong(why)
    }
}

/// Any but 0 will do: a test is worked out once, so the same number is in
/// the inputs and in the outputs that it was used for.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

struct Run {
    table: Table,
    /// The variables: those of the innermost loop last.
    scopes: Vec<HashMap<String, i64>>,
    steps: usize,
    random: u64,
}

impl Run {
    fn all(&mut self, list: &[Statement]) -> Result<(), Stop> {
        for statement in list {
            self.step()?;
            match statement {
                Statement::Row(values) => self.row(values)?,
                Statement::Let(name, value) => {
                    let value = self.value(value)?;
                    self.set(name, value);
                }
                Statement::Loop(name, count, inner) => {
                    let count = self.value(count)?;
                    self.scopes.push(HashMap::new());
                    for i in 0..count {
                        self.step()?;
                        self.set(name, i);
                        self.all(inner)?;
                    }
                    self.scopes.pop();
                }
                Statement::While(condition, inner) => {
                    while self.value(condition)? != 0 {
                        self.step()?;
                        self.all(inner)?;
                    }
                }
                Statement::ResetRandom => self.random = SEED,
            }
        }
        Ok(())
    }

    fn step(&mut self) -> Result<(), Stop> {
        self.steps += 1;
        if self.steps > MOST_STEPS { Err(Stop::Cut) } else { Ok(()) }
    }

    fn set(&mut self, name: &str, value: i64) {
        self.scopes.last_mut().expect("the outermost stays").insert(name.into(), value);
    }

    fn row(&mut self, values: &[Value]) -> Result<(), Stop> {
        if self.table.rows.len() == MOST_ROWS {
            return Err(Stop::Cut);
        }
        let mut row = Vec::new();
        for value in values {
            match value {
                Value::Cell(cell) => row.push(*cell),
                Value::Expression(e) => row.push(Cell::Number(self.value(e)?)),
                Value::Bits(count, e) => {
                    let (count, value) = (self.value(count)?, self.value(e)?);
                    if !(1..=64).contains(&count) {
                        return Err(Stop::Wrong(format!("{count} is no number of bits")));
                    }
                    row.extend((0..count).rev().map(|i| Cell::Number(value >> i & 1)));
                }
            }
        }
        let names = self.table.names.len();
        if row.len() != names {
            return Err(Stop::Wrong(format!("a row has {} values for {names} signals", row.len())));
        }
        self.table.rows.push(row);
        Ok(())
    }

    fn value(&mut self, e: &Expression) -> Result<i64, String> {
        Ok(match e {
            Expression::Number(n) => *n,
            Expression::Variable(name) => *self
                .scopes
                .iter()
                .rev()
                .find_map(|s| s.get(name))
                .ok_or_else(|| format!("{name:?} has no value when its rows are made"))?,
            Expression::Not(sign, a) => {
                let a = self.value(a)?;
                match *sign {
                    "-" => a.wrapping_neg(),
                    "~" => !a,
                    _ => i64::from(a == 0),
                }
            }
            Expression::Two(sign, a, b) => {
                let (a, b) = (self.value(a)?, self.value(b)?);
                match *sign {
                    "|" => a | b,
                    "^" => a ^ b,
                    "&" => a & b,
                    "=" => i64::from(a == b),
                    "!=" => i64::from(a != b),
                    "<" => i64::from(a < b),
                    ">" => i64::from(a > b),
                    "<=" => i64::from(a <= b),
                    ">=" => i64::from(a >= b),
                    "<<" => a.wrapping_shl(b as u32),
                    ">>" => a.wrapping_shr(b as u32),
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    _ if b == 0 => return Err("it divides by 0".into()),
                    "/" => a.wrapping_div(b),
                    _ => a.wrapping_rem(b),
                }
            }
            Expression::Call(Function::IfElse, v) => {
                let chosen = if self.value(&v[0])? != 0 { &v[1] } else { &v[2] };
                self.value(chosen)?
            }
            Expression::Call(Function::Random, v) => {
                let below = self.value(&v[0])? as u64;
                if below == 0 {
                    return Err("it divides by 0".into());
                }
                self.random ^= self.random << 13;
                self.random ^= self.random >> 7;
                self.random ^= self.random << 17;
                (self.random % below) as i64
            }
            Expression::Call(Function::SignExtend, v) => {
                let (bits, value) = (self.value(&v[0])?, self.value(&v[1])?);
                if !(1..=63).contains(&bits) {
                    return Err(format!("{bits} is no number of bits"));
                }
                value << (64 - bits) >> (64 - bits)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows as text, with commas between them.
    fn rows(text: &str) -> String {
        let table = table(text).unwrap();
        let cell = |c: &Cell| match c {
            Cell::Number(n) => n.to_string(),
            Cell::Any => "X".into(),
            Cell::Open => "Z".into(),
            Cell::Clock => "C".into(),
        };
        let row = |r: &Vec<Cell>| r.iter().map(cell).collect::<Vec<_>>().join(" ");
        table.rows.iter().map(row).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn plain_rows() {
        let text = "\n# a test\nA  B_{1} /Q # names\n0 1 X\n\n0x1F 0b101 z # two\r\nC 017 (3)";
        assert_eq!(table(text).unwrap().names, ["A", "B_{1}", "/Q"]);
        assert_eq!(rows(text), "0 1 X, 31 5 Z, C 15 3");
        assert_eq!(rows("a\n1.5:4\n1.0\n0xFFFFFFFFFFFFFFFF"), "24, 1065353216, -1");
    }

    #[test]
    fn loops() {
        assert_eq!(rows("a b\nrepeat(3) (n) (n*n)"), "0 0, 1 1, 2 4");
        let nested = "a b\nloop(i,2)\n let k=i*10;\n loop(j,2)\n (i) (k+j)\n end loop\nend loop\n9 9";
        assert_eq!(rows(nested), "0 0, 0 1, 1 10, 1 11, 9 9");
        assert_eq!(rows("a\nlet i=3;\nwhile(i>0)\n(i)\nlet i=i-1;\nend while"), "3, 2, 1");
        assert_eq!(rows("a b c d\nrepeat(2) bits(3,n+5) 0"), "1 0 1 0, 1 1 0 0");
    }

    #[test]
    fn expressions() {
        let value = |e: &str| rows(&format!("a\n({e})"));
        for (e, is) in [
            ("1+2*3", "7"),
            ("(1+2)*3", "9"),
            ("10-3-2", "5"),
            ("1|2^3&1", "3"),
            ("1<<2+1", "8"),
            ("5&3=3", "1"),
            ("-7/2", "-3"),
            ("-7%4", "-3"),
            ("~0", "-1"),
            ("!5+!0", "1"),
            ("2>=2", "1"),
            ("3!=3", "0"),
            ("signExt(4,9)", "-7"),
            ("signExt(4,7)", "7"),
            ("ite(1>2,5,6)", "6"),
            ("random(1)", "0"),
        ] {
            assert_eq!(value(e), is, "{e}");
        }
    }

    #[test]
    fn long_ones_are_cut() {
        let long = table("a\nrepeat(1<<20) 1").unwrap();
        assert!(long.cut && long.rows.len() == MOST_ROWS);
        assert!(!table("a\nrepeat(4096) 1").unwrap().cut);
        assert!(table("a\nwhile(1)\nend while").unwrap().cut);
        assert!(table("a\nloop(i,1<<60)\nend loop").unwrap().cut);
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (text, why) in [
            ("", "empty"),
            ("a b\n1", "a row has 1 values for 2 signals"),
            ("a\n(b)", "\"b\" has no value"),
            ("a\nfoo", "\"foo\" is not expected"),
            ("a\n1 $", "'$' is not expected"),
            ("a\nloop(i,2)\n1", "\"end loop\" is missing"),
            ("a\n(1", "not complete"),
            ("a\n(1/0)", "divides by 0"),
            ("a\n09", "\"09\" is not a number"),
            ("a\nprogram(1,2)", "loads a program"),
        ] {
            let error = table(text).unwrap_err();
            assert!(error.contains(why), "{text:?}: {error}");
        }
        assert!(table(&format!("a\n{}", "(".repeat(100_000))).unwrap_err().contains("too deeply"));
        assert!(table(&format!("a\n({}", "-".repeat(100_000))).unwrap_err().contains("too deeply"));
    }
}
