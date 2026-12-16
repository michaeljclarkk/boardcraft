use super::decimal::Decimal;
use std::collections::{HashMap, HashSet};

pub(super) const MAX_DEPENDENCIES: usize = 32;
pub(super) const EMPTY_DATE: &str = "A referenced date is empty. Set both dates to calculate DAYS.";
const EXPRESSION_LENGTH: &str = "Enter a numeric formula of 1–2,000 characters.";

pub(super) struct Expression {
    root: Node,
    pub(super) iso_date: Option<String>,
    pub(super) references: Vec<String>,
    pub(super) date_references: HashSet<String>,
}

impl Expression {
    pub(super) fn parse(source: &str) -> Result<Self, String> {
        if source.trim().is_empty() || source.encode_utf16().count() > 2_000 {
            return Err(EXPRESSION_LENGTH.into());
        }
        let mut parser = Parser {
            source,
            position: 0,
            depth: 0,
            tokens: 0,
            references: Vec::new(),
            date_references: HashSet::new(),
            number_references: HashSet::new(),
        };
        parser.whitespace();
        if parser.source[parser.position..].starts_with("FORMAT_DATE(") {
            parser.position += "FORMAT_DATE(".len();
            parser.whitespace();
            if !parser.source[parser.position..].starts_with('{') {
                return Err(parser.error("Choose a date column"));
            }
            let id = parser.reference(true)?;
            let Some(format) = parser.source[parser.position..]
                .trim()
                .strip_prefix(',')
                .map(str::trim)
                .and_then(|s| s.strip_suffix(')'))
                .map(str::trim)
            else {
                return Err(parser.error("Choose a date format"));
            };
            if format != "\"YYYY-MM-DD\"" {
                return Err(parser.error("Use YYYY-MM-DD for the date format"));
            }
            return Ok(Self {
                root: Node::Reference(id.clone()),
                iso_date: Some(id),
                references: parser.references,
                date_references: parser.date_references,
            });
        }
        let root = parser.binary(0)?;
        parser.whitespace();
        if parser.position != source.len() {
            return Err(parser.error("Unexpected input"));
        }
        Ok(Self {
            root,
            iso_date: None,
            references: parser.references,
            date_references: parser.date_references,
        })
    }

    pub(super) fn evaluate(
        &self,
        values: &HashMap<&str, Result<Decimal, String>>,
        dates: &HashMap<&str, i64>,
        today: i64,
    ) -> Result<Decimal, &'static str> {
        self.root.evaluate(values, dates, today)
    }
}

enum Node {
    Number(Decimal),
    Reference(String),
    Negate(Box<Node>),
    Binary(u8, Box<Node>, Box<Node>),
    Aggregate(Aggregate, Vec<Node>),
    Round(Box<Node>, u32),
    Days(DateOperand, DateOperand),
}

enum Aggregate {
    Sum,
    Minimum,
    Maximum,
}

enum DateOperand {
    Reference(String),
    Today,
}

impl DateOperand {
    fn evaluate(&self, dates: &HashMap<&str, i64>, today: i64) -> Result<i64, &'static str> {
        match self {
            Self::Reference(id) => dates.get(id.as_str()).copied().ok_or(EMPTY_DATE),
            Self::Today => Ok(today),
        }
    }
}

impl Node {
    fn evaluate(
        &self,
        values: &HashMap<&str, Result<Decimal, String>>,
        dates: &HashMap<&str, i64>,
        today: i64,
    ) -> Result<Decimal, &'static str> {
        let evaluate = |node: &Self| node.evaluate(values, dates, today);
        match self {
            Self::Number(value) => Ok(*value),
            Self::Reference(id) => values
                .get(id.as_str())
                .and_then(|value| value.as_ref().ok().copied())
                .ok_or("A referenced column is unavailable."),
            Self::Negate(node) => Ok(evaluate(node)?.negate()),
            Self::Binary(op, left, right) => {
                let left = evaluate(left)?;
                let right = evaluate(right)?;
                match op {
                    b'+' => left.add(right),
                    b'-' => left.add(right.negate()),
                    b'*' => left.multiply(right),
                    b'/' => left.divide(right),
                    _ => unreachable!("operators are checked by the parser"),
                }
            }
            Self::Aggregate(kind, entries) => {
                let mut entries = entries.iter();
                let first = evaluate(entries.next().expect("an aggregate has an argument"))?;
                entries.try_fold(first, |current, node| {
                    let next = evaluate(node)?;
                    match kind {
                        Aggregate::Sum => current.add(next),
                        Aggregate::Minimum => Ok(if current.cmp(next).is_lt() {
                            current
                        } else {
                            next
                        }),
                        Aggregate::Maximum => Ok(if current.cmp(next).is_lt() {
                            next
                        } else {
                            current
                        }),
                    }
                })
            }
            Self::Round(node, scale) => Ok(evaluate(node)?.round(*scale)),
            Self::Days(left, right) => {
                let days = left.evaluate(dates, today)? - right.evaluate(dates, today)?;
                Ok(Decimal::integer(i128::from(days)))
            }
        }
    }
}

struct Parser<'a> {
    source: &'a str,
    position: usize,
    depth: u8,
    tokens: usize,
    references: Vec<String>,
    date_references: HashSet<String>,
    number_references: HashSet<String>,
}

impl Parser<'_> {
    fn binary(&mut self, precedence: u8) -> Result<Node, String> {
        let mut left = self.unary()?;
        loop {
            self.whitespace();
            let (operator, operator_precedence) = match self.peek() {
                Some(op @ (b'+' | b'-')) => (op, 1),
                Some(op @ (b'*' | b'/')) => (op, 2),
                _ => break,
            };
            if operator_precedence <= precedence {
                break;
            }
            self.position += 1;
            self.token()?;
            let right = self.binary(operator_precedence)?;
            left = Node::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node, String> {
        self.whitespace();
        let Some(sign @ (b'+' | b'-')) = self.peek() else {
            return self.primary();
        };
        self.position += 1;
        self.token()?;
        self.enter()?;
        let operand = self.unary()?;
        self.depth -= 1;
        Ok(if sign == b'-' {
            Node::Negate(Box::new(operand))
        } else {
            operand
        })
    }

    fn primary(&mut self) -> Result<Node, String> {
        self.whitespace();
        self.token()?;
        match self.peek() {
            Some(b'(') => {
                self.position += 1;
                self.enter()?;
                let result = self.binary(0)?;
                self.require(b')')?;
                self.depth -= 1;
                Ok(result)
            }
            Some(b'{') => Ok(Node::Reference(self.reference(false)?)),
            Some(letter) if letter.is_ascii_alphabetic() => self.function(),
            _ => {
                let start = self.position;
                while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'.') {
                    self.position += 1;
                }
                let source = &self.source[start..self.position];
                if let Some(number) = Decimal::parse(source) {
                    Ok(Node::Number(number))
                } else if super::super::number_can_round(source) {
                    Err(self.error("This number cannot be represented exactly without rounding"))
                } else {
                    Err(self.error("Enter a number, column reference or supported function"))
                }
            }
        }
    }

    fn function(&mut self) -> Result<Node, String> {
        let name = self.word().to_ascii_uppercase();
        if !matches!(name.as_str(), "SUM" | "MIN" | "MAX" | "ROUND" | "DAYS") {
            return Err(self.error("Supported functions are SUM, MIN, MAX, ROUND and DAYS; TODAY() is a date operand for DAYS"));
        }
        self.require(b'(')?;
        self.enter()?;
        let result = if name == "DAYS" {
            let first = self.date_operand()?;
            self.require(b',')?;
            let second = self.date_operand()?;
            self.require(b')')?;
            Node::Days(first, second)
        } else {
            let mut args = vec![self.binary(0)?];
            self.whitespace();
            while self.peek() == Some(b',') {
                self.position += 1;
                self.token()?;
                args.push(self.binary(0)?);
                if args.len() > 32 {
                    return Err(self.error("Functions support up to 32 arguments"));
                }
                self.whitespace();
            }
            self.require(b')')?;
            match name.as_str() {
                "ROUND" => {
                    let [_, Node::Number(scale)] = args.as_slice() else {
                        return Err(self.round_error());
                    };
                    let scale = scale.round_scale().ok_or_else(|| self.round_error())?;
                    Node::Round(Box::new(args.remove(0)), scale)
                }
                "MIN" => Node::Aggregate(Aggregate::Minimum, args),
                "MAX" => Node::Aggregate(Aggregate::Maximum, args),
                _ => Node::Aggregate(Aggregate::Sum, args),
            }
        };
        self.depth -= 1;
        Ok(result)
    }

    fn round_error(&self) -> String {
        self.error("ROUND needs a value and a constant number of decimal places from 0 to 28")
    }

    fn reference(&mut self, date: bool) -> Result<String, String> {
        self.position += 1;
        let start = self.position;
        let Some(end) = self.source[self.position..].find('}') else {
            self.position = self.source.len();
            return Err(self.error("A column reference needs a closing brace"));
        };
        self.position += end + 1;
        let id = self.source[start..start + end].trim();
        if !(1..=100).contains(&id.encode_utf16().count()) || id.contains('{') {
            return Err(self.error("Use a stable column ID inside braces"));
        }
        if !self.references.iter().any(|reference| reference == id) {
            self.references.push(id.to_owned());
            if self.references.len() > MAX_DEPENDENCIES {
                return Err(self.error("Use up to 32 referenced columns"));
            }
        }
        let (used, other) = if date {
            (&mut self.date_references, &self.number_references)
        } else {
            (&mut self.number_references, &self.date_references)
        };
        if other.contains(id) {
            return Err(self.error("A column cannot be used as both a number and a date"));
        }
        used.insert(id.to_owned());
        Ok(id.to_owned())
    }

    fn date_operand(&mut self) -> Result<DateOperand, String> {
        self.whitespace();
        self.token()?;
        if self.peek() == Some(b'{') {
            return self.reference(true).map(DateOperand::Reference);
        }
        if !self.word().eq_ignore_ascii_case("TODAY") {
            return Err(self.error("DAYS needs Date column references or TODAY()"));
        }
        self.require(b'(')?;
        self.require(b')')?;
        Ok(DateOperand::Today)
    }

    fn word(&mut self) -> &str {
        let start = self.position;
        while self
            .peek()
            .is_some_and(|letter| letter.is_ascii_alphabetic())
        {
            self.position += 1;
        }
        &self.source[start..self.position]
    }

    fn require(&mut self, character: u8) -> Result<(), String> {
        self.whitespace();
        if self.peek() != Some(character) {
            return Err(self.error(&format!("Expected '{}'", char::from(character))));
        }
        self.position += 1;
        self.token()
    }

    fn peek(&self) -> Option<u8> {
        self.source.as_bytes().get(self.position).copied()
    }

    fn whitespace(&mut self) {
        for character in self.source[self.position..]
            .chars()
            .take_while(|c| c.is_whitespace())
        {
            self.position += character.len_utf8();
        }
    }

    fn token(&mut self) -> Result<(), String> {
        self.tokens += 1;
        if self.tokens > 256 {
            return Err(self.error("The formula exceeds 256 tokens"));
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 24 {
            return Err(self.error("The formula exceeds 24 nested expressions"));
        }
        Ok(())
    }

    fn error(&self, message: &str) -> String {
        let position = self.source[..self.position].encode_utf16().count() + 1;
        format!("{message} at character {position}.")
    }
}
