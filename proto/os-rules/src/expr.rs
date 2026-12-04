//! The `expr` condition: a small boolean language over the machine's state, parsed when a rule is saved
//! (unknown names and bad syntax are errors then) and evaluated without side effects.
//!
//! `battery < 30 && !charging`, `workspace == "work" or app == "firefox"`, `hour >= 22 || weekday == "sat"`,
//! `running("steam")`. Values: numbers, "strings" or 'strings', true, false. Operators: == != < <= > >=,
//! && / and, || / or, ! / not, parentheses. A comparison with an unknown value (no battery) is false.
use std::fmt;

/// The names an expression can read.
pub const VARS: [&str; 10] = ["battery", "charging", "online", "workspace", "app", "hour", "minute", "weekday", "time", "date"];
const MAX_LEN: usize = 300;
const MAX_DEPTH: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
}

/// What an expression reads its names from.
pub trait Env {
    fn var(&self, name: &str) -> Val;
    fn running(&self, class: &str) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Lit(Val),
    Var(String),
    Running(String),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Cmp(Op, Box<Node>, Box<Node>),
}

#[derive(Clone, PartialEq)]
pub struct Expr {
    pub src: String,
    node: Node,
}

impl fmt::Debug for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Expr({})", self.src)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '(' || c == ')' {
            out.push(if c == '(' { Tok::LParen } else { Tok::RParen });
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            let end = chars[i + 1..].iter().position(|x| *x == c).ok_or("a string is not closed")?;
            out.push(Tok::Str(chars[i + 1..i + 1 + end].iter().collect()));
            i += end + 2;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let t: String = chars[start..i].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("\"{t}\" is not a number"))?));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect::<String>().to_lowercase()));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let op = ["==", "!=", "<=", ">=", "&&", "||"].into_iter().find(|o| *o == two);
        if let Some(op) = op {
            out.push(Tok::Op(op));
            i += 2;
            continue;
        }
        let op = ["<", ">", "!"].into_iter().find(|o| o.starts_with(c)).ok_or_else(|| format!("unexpected \"{c}\""))?;
        out.push(Tok::Op(op));
        i += 1;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn is_word(&self, words: &[&str]) -> bool {
        match self.peek() {
            Some(Tok::Op(o)) => words.contains(o),
            Some(Tok::Ident(w)) => words.contains(&w.as_str()),
            _ => false,
        }
    }

    fn or(&mut self) -> Result<Node, String> {
        let mut left = self.and()?;
        while self.is_word(&["||", "or"]) {
            self.at += 1;
            left = Node::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Node, String> {
        let mut left = self.not()?;
        while self.is_word(&["&&", "and"]) {
            self.at += 1;
            left = Node::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Node, String> {
        if self.is_word(&["!", "not"]) {
            self.at += 1;
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err("nested too deeply".into());
            }
            let inner = self.not()?;
            self.depth -= 1;
            return Ok(Node::Not(Box::new(inner)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Node, String> {
        let left = self.atom()?;
        let op = match self.peek() {
            Some(Tok::Op("==")) => Op::Eq,
            Some(Tok::Op("!=")) => Op::Ne,
            Some(Tok::Op("<")) => Op::Lt,
            Some(Tok::Op("<=")) => Op::Le,
            Some(Tok::Op(">")) => Op::Gt,
            Some(Tok::Op(">=")) => Op::Ge,
            _ => return Ok(left),
        };
        self.at += 1;
        Ok(Node::Cmp(op, Box::new(left), Box::new(self.atom()?)))
    }

    fn atom(&mut self) -> Result<Node, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Node::Lit(Val::Num(n))),
            Some(Tok::Str(s)) => Ok(Node::Lit(Val::Str(s))),
            Some(Tok::LParen) => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err("nested too deeply".into());
                }
                let inner = self.or()?;
                self.depth -= 1;
                match self.next() {
                    Some(Tok::RParen) => Ok(inner),
                    _ => Err("a \"(\" is not closed".into()),
                }
            }
            Some(Tok::Ident(w)) => match w.as_str() {
                "true" => Ok(Node::Lit(Val::Bool(true))),
                "false" => Ok(Node::Lit(Val::Bool(false))),
                "running" => {
                    let arg = match (self.next(), self.next(), self.next()) {
                        (Some(Tok::LParen), Some(Tok::Str(s)), Some(Tok::RParen)) => s,
                        _ => return Err("running needs one quoted window class: running(\"steam\")".into()),
                    };
                    Ok(Node::Running(arg.to_lowercase()))
                }
                v if VARS.contains(&v) => Ok(Node::Var(w)),
                _ => Err(format!("unknown name \"{w}\" (known: {}, running(\"class\"))", VARS.join(", "))),
            },
            Some(t) => Err(format!("unexpected {t:?}")),
            None => Err("the expression ends too early".into()),
        }
    }
}

impl Expr {
    pub fn parse(src: &str) -> Result<Expr, String> {
        let src = src.trim();
        if src.is_empty() {
            return Err("expr is empty".into());
        }
        if src.chars().count() > MAX_LEN {
            return Err(format!("expr is longer than {MAX_LEN} characters"));
        }
        let mut p = Parser { toks: lex(src).map_err(|e| format!("expr: {e}"))?, at: 0, depth: 0 };
        let node = p.or().map_err(|e| format!("expr: {e}"))?;
        if p.at < p.toks.len() {
            return Err(format!("expr: unexpected {:?} after the end", p.toks[p.at]));
        }
        Ok(Expr { src: src.to_string(), node })
    }

    pub fn eval(&self, env: &dyn Env) -> bool {
        truthy(&eval(&self.node, env))
    }
}

fn truthy(v: &Val) -> bool {
    match v {
        Val::Bool(b) => *b,
        Val::Num(n) => *n != 0.0,
        Val::Str(s) => !s.is_empty(),
        Val::Null => false,
    }
}

fn eval(n: &Node, env: &dyn Env) -> Val {
    match n {
        Node::Lit(v) => v.clone(),
        Node::Var(name) => env.var(name),
        Node::Running(class) => Val::Bool(env.running(class)),
        Node::Not(x) => Val::Bool(!truthy(&eval(x, env))),
        Node::And(a, b) => Val::Bool(truthy(&eval(a, env)) && truthy(&eval(b, env))),
        Node::Or(a, b) => Val::Bool(truthy(&eval(a, env)) || truthy(&eval(b, env))),
        Node::Cmp(op, a, b) => {
            let (a, b) = (eval(a, env), eval(b, env));
            let ord = match (&a, &b) {
                (Val::Num(x), Val::Num(y)) => x.partial_cmp(y),
                (Val::Str(x), Val::Str(y)) => Some(x.to_lowercase().cmp(&y.to_lowercase())),
                (Val::Bool(x), Val::Bool(y)) => Some(x.cmp(y)),
                // A number given as text ("30") still compares with a number.
                (Val::Num(x), Val::Str(y)) => y.trim().parse::<f64>().ok().and_then(|y| x.partial_cmp(&y)),
                (Val::Str(x), Val::Num(y)) => x.trim().parse::<f64>().ok().and_then(|x| x.partial_cmp(y)),
                _ => None,
            };
            use std::cmp::Ordering::*;
            Val::Bool(match (op, ord) {
                (_, None) => *op == Op::Ne && a != Val::Null && b != Val::Null,
                (Op::Eq, Some(o)) => o == Equal,
                (Op::Ne, Some(o)) => o != Equal,
                (Op::Lt, Some(o)) => o == Less,
                (Op::Le, Some(o)) => o != Greater,
                (Op::Gt, Some(o)) => o == Greater,
                (Op::Ge, Some(o)) => o != Less,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct E;
    impl Env for E {
        fn var(&self, name: &str) -> Val {
            match name {
                "battery" => Val::Num(25.0),
                "charging" => Val::Bool(false),
                "workspace" => Val::Str("work".into()),
                "app" => Val::Str("Firefox".into()),
                "hour" => Val::Num(22.0),
                "time" => Val::Str("22:15".into()),
                "weekday" => Val::Str("fri".into()),
                _ => Val::Null,
            }
        }
        fn running(&self, class: &str) -> bool {
            class == "steam"
        }
    }

    fn t(s: &str) -> bool {
        Expr::parse(s).unwrap_or_else(|e| panic!("{s}: {e}")).eval(&E)
    }

    #[test]
    fn evaluates() {
        assert!(t("battery < 30 && !charging"));
        assert!(t("battery < 30 and not charging"));
        assert!(!t("battery >= 30 || charging"));
        assert!(t("workspace == \"WORK\" or app == 'x'"));
        assert!(t("app == 'firefox'"));
        assert!(t("hour >= 22 && weekday == 'fri'"));
        assert!(t("time >= '22:00' && time < '23:00'"));
        assert!(t("running(\"Steam\")"));
        assert!(!t("running('discord')"));
        assert!(t("(battery < 10) || (workspace != 'fun' && true)"));
        assert!(t("battery == '25'"));
        assert!(t("!(battery > 50)"));
        // Unknown values: comparisons are false, != too.
        assert!(!t("online == true") && !t("online != true") && !t("date < '2027-01-01'"));
    }

    #[test]
    fn rejects() {
        for bad in ["", "battery <", "batery < 3", "(battery < 3", "battery < 3)", "running(steam)", "\"open", "battery $ 3", "rm -rf"] {
            assert!(Expr::parse(bad).is_err(), "{bad}");
        }
        assert!(Expr::parse(&"(".repeat(40)).is_err());
        assert!(Expr::parse(&"x".repeat(400)).unwrap_err().contains("longer"));
        assert!(Expr::parse("foo == 1").unwrap_err().contains("unknown name \"foo\""));
    }
}
