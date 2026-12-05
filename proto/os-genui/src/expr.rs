//! Expressions: the tiny pure language of tile apps. A tile computes text (`{{= expr }}`), decides
//! what shows (`when`) and what its keys write (ops.rs `"=expr"` values) with it; nothing in it can
//! run a program, touch a file or loop.
//!
//!   literals     12  3.5  'text'  "text"  true  false  null  [1, state.n, 'a'] (a list)
//!   references   state.a.b  state.list[0]  state['my-key']  data.current.temp  now (unix seconds)
//!   operators    + - * / %  (+ joins text when either side is text)  == != < <= > >=  && || !
//!                cond ? a : b  (parentheses group)
//!   functions    eval(text) (arithmetic in a string: 12×(3+4)/2, 50% = 0.5), calc(text) (the calculator
//!                engine, os-calc: units and conversions too, '5 km to mi' → '3.1068559611 mi'; text out,
//!                sandboxed and cut off after 250 ms), len, num, str, round(x, n?),
//!                floor, abs, min, max, sum(list, field?), fixed(x, n), slice(x, start, end?), last,
//!                join(list, sep?), upper, today(list) (the items, or records by `ts`, of the local day),
//!                month(list) (the same, of the local month), streak(list) (local days in a row with an
//!                item, ending today, or yesterday while today has none),
//!                if(c, a, b) (only the branch taken is evaluated), mod(a, b) (never negative: wraps a
//!                grid), includes(list or text, x), keys(object), values(object), random() (0..1),
//!                random(n) (a whole 0..n-1), random(a, b) (a whole a..b; seeded per tick, so a test can
//!                replay it), map(list, x => expr), filter(list, x => expr) (`x` names each item; at
//!                most 2048 items)
//!
//! A missing value is null: null counts as 0 in arithmetic and as "" when joined to text. `&&` and
//! `||` return one of their sides (`state.name || 'Anon'`). Numbers come out rounded to 12
//! significant digits (0.1 + 0.2 is 0.3) and whole numbers stay integers.
//!
//! This module has no GPUI dependency: os-mcp includes it (`#[path]`) to check expressions when the
//! agent renders a tile.
use serde_json::Value;

/// Longest expression source, in characters.
pub const MAX_LEN: usize = 400;
/// Longest `eval` input and longest text an expression may produce.
const EVAL_MAX: usize = 200;
const TEXT_MAX: usize = 4000;
const DEPTH_MAX: usize = 32;

/// Items `map` and `filter` go through at most.
const EACH_MAX: usize = 2048;

/// What an expression reads.
pub struct Env<'a> {
    /// The tile's state (state.json).
    pub state: &'a Value,
    /// The tile's source data (null without a source).
    pub data: &'a Value,
    /// Now, in unix seconds.
    pub now: f64,
    /// The start of the local day, in unix seconds (for `today`).
    pub today: f64,
    /// `random`'s generator (seeded from `now`, so one moment draws the same numbers).
    rng: std::cell::Cell<u64>,
    /// The names `map` and `filter` bind, innermost last.
    locals: std::cell::RefCell<Vec<(String, Value)>>,
}

impl<'a> Env<'a> {
    pub fn new(state: &'a Value, data: &'a Value, now: f64, today: f64) -> Self {
        Env { state, data, now, today, rng: std::cell::Cell::new(now.to_bits() ^ 0x9E37_79B9_7F4A_7C15), locals: Default::default() }
    }

    /// The next random number in 0..1 (xorshift64*).
    fn random(&self) -> f64 {
        let mut x = self.rng.get() | 1;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng.set(x);
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Lit(Value),
    State,
    Data,
    Now,
    Get(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(Bin, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
    /// A name `map` or `filter` binds.
    Var(String),
    /// A list written out: [a, b, ...].
    List(Vec<Expr>),
    /// map / filter: the list, the item's name and the body.
    Each(Func, Box<Expr>, String, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Func {
    Eval,
    Calc,
    Len,
    Num,
    Str,
    Round,
    Floor,
    Abs,
    Min,
    Max,
    Sum,
    Fixed,
    Slice,
    Last,
    Join,
    Upper,
    Today,
    If,
    Mod,
    Includes,
    Keys,
    Values,
    Random,
    Map,
    Filter,
    Streak,
    Month,
}

const FUNCS: [(&str, Func, usize, usize); 27] = [
    ("eval", Func::Eval, 1, 1),
    ("calc", Func::Calc, 1, 1),
    ("len", Func::Len, 1, 1),
    ("num", Func::Num, 1, 1),
    ("str", Func::Str, 1, 1),
    ("round", Func::Round, 1, 2),
    ("floor", Func::Floor, 1, 1),
    ("abs", Func::Abs, 1, 1),
    ("min", Func::Min, 1, 8),
    ("max", Func::Max, 1, 8),
    ("sum", Func::Sum, 1, 2),
    ("fixed", Func::Fixed, 2, 2),
    ("slice", Func::Slice, 2, 3),
    ("last", Func::Last, 1, 1),
    ("join", Func::Join, 1, 2),
    ("upper", Func::Upper, 1, 1),
    ("today", Func::Today, 1, 1),
    ("if", Func::If, 3, 3),
    ("mod", Func::Mod, 2, 2),
    ("includes", Func::Includes, 2, 2),
    ("keys", Func::Keys, 1, 1),
    ("values", Func::Values, 1, 1),
    ("random", Func::Random, 0, 2),
    ("map", Func::Map, 2, 2),
    ("filter", Func::Filter, 2, 2),
    ("streak", Func::Streak, 1, 1),
    ("month", Func::Month, 1, 1),
];

/// The function names, for error messages and the brief.
pub fn function_names() -> Vec<&'static str> {
    FUNCS.iter().map(|f| f.0).collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
}

const OPS: [&str; 23] = ["=>", "==", "!=", "<=", ">=", "&&", "||", "+", "-", "*", "/", "%", "<", ">", "!", "(", ")", "[", "]", ",", ".", "?", ":"];

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            out.push(Tok::Num(s.parse().map_err(|_| format!("bad number {s}"))?));
        } else if c == '\'' || c == '"' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err("unclosed text quote".into()),
                    Some(&q) if q == c => break,
                    Some('\\') if chars.get(i + 1).is_some() => {
                        s.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    Some(&x) => s.push(x),
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
        } else {
            let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
            let op = OPS.iter().find(|o| o.len() == 2 && **o == two).or_else(|| OPS.iter().find(|o| o.len() == 1 && o.starts_with(c)));
            match op {
                Some(o) => {
                    out.push(Tok::Op(o));
                    i += o.len();
                }
                None => return Err(format!("unexpected '{c}'")),
            }
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    depth: usize,
    /// Names bound by the map / filter bodies being parsed.
    scope: Vec<String>,
}

/// Parses an expression (a leading `=` is allowed and ignored).
pub fn parse(src: &str) -> Result<Expr, String> {
    let src = src.trim();
    let src = src.strip_prefix('=').unwrap_or(src);
    if src.chars().count() > MAX_LEN {
        return Err(format!("expression longer than {MAX_LEN} characters"));
    }
    if src.trim().is_empty() {
        return Err("empty expression".into());
    }
    let mut p = Parser { toks: lex(src)?, at: 0, depth: 0, scope: Vec::new() };
    let e = p.cond()?;
    match p.toks.get(p.at) {
        None => Ok(e),
        Some(t) => Err(format!("unexpected {} after the expression", show(t))),
    }
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Num(n) => n.to_string(),
        Tok::Str(s) => format!("'{s}'"),
        Tok::Ident(s) => s.clone(),
        Tok::Op(o) => format!("'{o}'"),
    }
}

impl Parser {
    fn peek_op(&self, op: &str) -> bool {
        matches!(self.toks.get(self.at), Some(Tok::Op(o)) if *o == op)
    }

    fn eat(&mut self, op: &str) -> bool {
        let yes = self.peek_op(op);
        if yes {
            self.at += 1;
        }
        yes
    }

    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(format!("expected '{op}'"))
        }
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > DEPTH_MAX {
            Err("expression nested too deeply".into())
        } else {
            Ok(())
        }
    }

    fn cond(&mut self) -> Result<Expr, String> {
        self.deeper()?;
        let c = self.or()?;
        let e = if self.eat("?") {
            let a = self.cond()?;
            self.expect(":")?;
            let b = self.cond()?;
            Expr::Cond(Box::new(c), Box::new(a), Box::new(b))
        } else {
            c
        };
        self.depth -= 1;
        Ok(e)
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut e = self.and()?;
        while self.eat("||") {
            e = Expr::Or(Box::new(e), Box::new(self.and()?));
        }
        Ok(e)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut e = self.equality()?;
        while self.eat("&&") {
            e = Expr::And(Box::new(e), Box::new(self.equality()?));
        }
        Ok(e)
    }

    fn binary(&mut self, ops: &[(&str, Bin)], next: fn(&mut Self) -> Result<Expr, String>) -> Result<Expr, String> {
        let mut e = next(self)?;
        'outer: loop {
            for (o, b) in ops {
                if self.eat(o) {
                    e = Expr::Bin(*b, Box::new(e), Box::new(next(self)?));
                    continue 'outer;
                }
            }
            return Ok(e);
        }
    }

    fn equality(&mut self) -> Result<Expr, String> {
        self.binary(&[("==", Bin::Eq), ("!=", Bin::Ne)], Self::compare)
    }

    fn compare(&mut self) -> Result<Expr, String> {
        self.binary(&[("<=", Bin::Le), (">=", Bin::Ge), ("<", Bin::Lt), (">", Bin::Gt)], Self::sum)
    }

    fn sum(&mut self) -> Result<Expr, String> {
        self.binary(&[("+", Bin::Add), ("-", Bin::Sub)], Self::product)
    }

    fn product(&mut self) -> Result<Expr, String> {
        self.binary(&[("*", Bin::Mul), ("/", Bin::Div), ("%", Bin::Rem)], Self::unary)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            self.deeper()?;
            let e = Expr::Not(Box::new(self.unary()?));
            self.depth -= 1;
            return Ok(e);
        }
        if self.eat("-") {
            self.deeper()?;
            let e = Expr::Neg(Box::new(self.unary()?));
            self.depth -= 1;
            return Ok(e);
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        loop {
            if self.eat(".") {
                match self.toks.get(self.at).cloned() {
                    Some(Tok::Ident(name)) => {
                        self.at += 1;
                        e = Expr::Get(Box::new(e), Box::new(Expr::Lit(Value::String(name))));
                    }
                    Some(Tok::Num(n)) if n.fract() == 0.0 => {
                        self.at += 1;
                        e = Expr::Get(Box::new(e), Box::new(Expr::Lit(Value::from(n as i64))));
                    }
                    _ => return Err("expected a name after '.'".into()),
                }
            } else if self.eat("[") {
                let i = self.cond()?;
                self.expect("]")?;
                e = Expr::Get(Box::new(e), Box::new(i));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let Some(t) = self.toks.get(self.at).cloned() else { return Err("the expression ends too early".into()) };
        self.at += 1;
        match t {
            Tok::Num(n) => Ok(Expr::Lit(number(n).unwrap_or(Value::Null))),
            Tok::Str(s) => Ok(Expr::Lit(Value::String(s))),
            Tok::Op("(") => {
                let e = self.cond()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Op("[") => {
                let mut items = Vec::new();
                if !self.eat("]") {
                    loop {
                        items.push(self.cond()?);
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Expr::List(items))
            }
            Tok::Ident(name) => match name.as_str() {
                "true" => Ok(Expr::Lit(Value::Bool(true))),
                "false" => Ok(Expr::Lit(Value::Bool(false))),
                "null" => Ok(Expr::Lit(Value::Null)),
                "state" => Ok(Expr::State),
                "data" => Ok(Expr::Data),
                "now" => Ok(Expr::Now),
                _ if self.scope.contains(&name) => Ok(Expr::Var(name)),
                _ => {
                    let Some(&(_, f, lo, hi)) = FUNCS.iter().find(|f| f.0 == name) else {
                        return Err(format!(
                            "unknown name \"{name}\": read state.<key>, data.<path> or now; functions: {}",
                            function_names().join(", ")
                        ));
                    };
                    self.expect("(")?;
                    if matches!(f, Func::Map | Func::Filter) {
                        return self.each(f, &name);
                    }
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.cond()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    if args.len() < lo || args.len() > hi {
                        return Err(format!("{name} takes {lo}{} argument(s), got {}", if hi > lo { format!("..{hi}") } else { String::new() }, args.len()));
                    }
                    Ok(Expr::Call(f, args))
                }
            },
            other => Err(format!("unexpected {}", show(&other))),
        }
    }
}

impl Parser {
    /// `map(list, x => body)` after its "(": the list, the item's name and the body.
    fn each(&mut self, f: Func, name: &str) -> Result<Expr, String> {
        let list = self.cond()?;
        self.expect(",")?;
        let item = match (self.toks.get(self.at).cloned(), self.toks.get(self.at + 1)) {
            (Some(Tok::Ident(x)), Some(Tok::Op("=>"))) if !["state", "data", "now", "true", "false", "null"].contains(&x.as_str()) => x,
            _ => return Err(format!("{name}(list, x => expression): name each item, then =>")),
        };
        self.at += 2;
        self.scope.push(item.clone());
        let body = self.cond();
        self.scope.pop();
        let body = body?;
        self.expect(")")?;
        Ok(Expr::Each(f, Box::new(list), item, Box::new(body)))
    }
}

/// Parses and evaluates `src`.
pub fn eval_str(src: &str, env: &Env) -> Result<Value, String> {
    eval(&parse(src)?, env)
}

/// Evaluates an expression.
pub fn eval(e: &Expr, env: &Env) -> Result<Value, String> {
    Ok(match e {
        Expr::Lit(v) => v.clone(),
        Expr::State => env.state.clone(),
        Expr::Data => env.data.clone(),
        Expr::Now => number(env.now)?,
        Expr::Get(base, key) => {
            let base = eval(base, env)?;
            let key = eval(key, env)?;
            index(&base, &key).cloned().unwrap_or(Value::Null)
        }
        Expr::Not(x) => Value::Bool(!truthy(&eval(x, env)?)),
        Expr::Neg(x) => number(-arith(&eval(x, env)?)?)?,
        Expr::And(a, b) => {
            let a = eval(a, env)?;
            if truthy(&a) {
                eval(b, env)?
            } else {
                a
            }
        }
        Expr::Or(a, b) => {
            let a = eval(a, env)?;
            if truthy(&a) {
                a
            } else {
                eval(b, env)?
            }
        }
        Expr::Cond(c, a, b) => {
            if truthy(&eval(c, env)?) {
                eval(a, env)?
            } else {
                eval(b, env)?
            }
        }
        Expr::Bin(op, a, b) => binary(*op, &eval(a, env)?, &eval(b, env)?)?,
        Expr::Call(Func::If, args) => {
            if truthy(&eval(&args[0], env)?) {
                eval(&args[1], env)?
            } else {
                eval(&args[2], env)?
            }
        }
        Expr::List(items) => Value::Array(items.iter().map(|x| eval(x, env)).collect::<Result<_, _>>()?),
        Expr::Var(name) => env.locals.borrow().iter().rev().find(|(n, _)| n == name).map_or(Value::Null, |(_, v)| v.clone()),
        Expr::Each(f, list, item, body) => {
            let items = eval(list, env)?;
            let items = match &items {
                Value::Object(m) => m.values().cloned().collect(),
                other => self::list(other, if *f == Func::Map { "map" } else { "filter" })?.to_vec(),
            };
            if items.len() > EACH_MAX {
                return Err(format!("map/filter: more than {EACH_MAX} items"));
            }
            let mut out = Vec::new();
            for x in items {
                env.locals.borrow_mut().push((item.clone(), x.clone()));
                let r = eval(body, env);
                env.locals.borrow_mut().pop();
                let r = r?;
                match f {
                    Func::Map => out.push(r),
                    _ if truthy(&r) => out.push(x),
                    _ => {}
                }
            }
            Value::Array(out)
        }
        Expr::Call(f, args) => {
            let args = args.iter().map(|a| eval(a, env)).collect::<Result<Vec<_>, _>>()?;
            call(*f, &args, env)?
        }
    })
}

/// A field of an object, or an item of an array (negative indexes count from the end).
fn index<'a>(base: &'a Value, key: &Value) -> Option<&'a Value> {
    match (base, key) {
        (Value::Object(m), Value::String(k)) => m.get(k),
        (Value::Array(a), k) => {
            let i = as_num(k)?;
            if i.fract() != 0.0 {
                return None;
            }
            let i = if i < 0.0 { a.len() as f64 + i } else { i };
            (i >= 0.0).then(|| a.get(i as usize)).flatten()
        }
        _ => None,
    }
}

/// Falsy: null, false, 0, "", [] and {}.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// A number, or a numeric string ("42", " 3.5 ").
fn as_num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A value in arithmetic: null is 0, a numeric string its number, anything else an error.
fn arith(v: &Value) -> Result<f64, String> {
    match v {
        Value::Null => Ok(0.0),
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        other => as_num(other).ok_or_else(|| format!("{} is not a number", short(other))),
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 24 {
        format!("{}…", s.chars().take(24).collect::<String>())
    } else {
        s
    }
}

/// A finite number rounded to 12 significant digits; whole numbers become integers.
pub fn number(x: f64) -> Result<Value, String> {
    if !x.is_finite() {
        return Err("the result is not a number (a division by zero?)".into());
    }
    let x: f64 = format!("{x:.11e}").parse().unwrap_or(x);
    let x = if x == 0.0 { 0.0 } else { x };
    Ok(if x.fract() == 0.0 && x.abs() < 1e15 { Value::from(x as i64) } else { Value::from(x) })
}

/// A value as text: strings as they are, null as "", numbers as written.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{}", x as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn checked_text(s: String) -> Result<Value, String> {
    if s.chars().count() > TEXT_MAX {
        Err(format!("text longer than {TEXT_MAX} characters"))
    } else {
        Ok(Value::String(s))
    }
}

fn binary(op: Bin, a: &Value, b: &Value) -> Result<Value, String> {
    use std::cmp::Ordering;
    let ordering = || -> Option<Ordering> {
        match (as_num(a), as_num(b)) {
            (Some(x), Some(y)) if a.is_number() || b.is_number() => x.partial_cmp(&y),
            _ => match (a, b) {
                (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
                _ => as_num(a)?.partial_cmp(&as_num(b)?),
            },
        }
    };
    Ok(match op {
        Bin::Add if a.is_string() || b.is_string() => checked_text(text(a) + &text(b))?,
        Bin::Add => number(arith(a)? + arith(b)?)?,
        Bin::Sub => number(arith(a)? - arith(b)?)?,
        Bin::Mul => number(arith(a)? * arith(b)?)?,
        Bin::Div => number(arith(a)? / arith(b)?)?,
        Bin::Rem => number(arith(a)? % arith(b)?)?,
        Bin::Eq => Value::Bool(a == b || ordering() == Some(Ordering::Equal)),
        Bin::Ne => Value::Bool(!(a == b || ordering() == Some(Ordering::Equal))),
        Bin::Lt => Value::Bool(ordering() == Some(Ordering::Less)),
        Bin::Le => Value::Bool(matches!(ordering(), Some(Ordering::Less | Ordering::Equal))),
        Bin::Gt => Value::Bool(ordering() == Some(Ordering::Greater)),
        Bin::Ge => Value::Bool(matches!(ordering(), Some(Ordering::Greater | Ordering::Equal))),
    })
}

fn list<'a>(v: &'a Value, f: &str) -> Result<&'a [Value], String> {
    match v {
        Value::Array(a) => Ok(a),
        Value::Null => Ok(&[]),
        other => Err(format!("{f}: {} is not a list", short(other))),
    }
}

/// A record's moment: the item itself when it is a number, else its `ts`.
fn moment(v: &Value) -> Option<f64> {
    match v {
        Value::Object(m) => m.get("ts").and_then(as_num),
        other => as_num(other),
    }
}

fn call(f: Func, args: &[Value], env: &Env) -> Result<Value, String> {
    if f == Func::Random {
        let r = env.random();
        return match args {
            [] => number(r),
            [n] => number((r * arith(n)?.floor().max(0.0)).floor()),
            [lo, hi, ..] => {
                let (lo, hi) = (arith(lo)?.floor(), arith(hi)?.floor());
                number(lo + (r * (hi - lo + 1.0).max(0.0)).floor())
            }
        };
    }
    let a = &args[0];
    let arg = |i: usize| args.get(i);
    Ok(match f {
        Func::Eval => match a {
            Value::Null => Value::Null,
            Value::String(s) if s.trim().is_empty() => Value::Null,
            other => number(arithmetic(&text(other))?)?,
        },
        Func::Calc => match a {
            Value::Null => Value::Null,
            Value::String(s) if s.trim().is_empty() => Value::Null,
            other => Value::String(calc(&text(other))?),
        },
        Func::Len => Value::from(match a {
            Value::Null => 0,
            Value::String(s) => s.chars().count(),
            Value::Array(x) => x.len(),
            Value::Object(m) => m.len(),
            other => text(other).chars().count(),
        }),
        Func::Num => as_num(a).map_or(Ok(Value::Null), number)?,
        Func::Str => checked_text(text(a))?,
        Func::Round => {
            let n = arg(1).map(arith).transpose()?.unwrap_or(0.0).clamp(0.0, 10.0) as i32;
            let p = 10f64.powi(n);
            number((arith(a)? * p).round() / p)?
        }
        Func::Floor => number(arith(a)?.floor())?,
        Func::Abs => number(arith(a)?.abs())?,
        Func::Min | Func::Max => {
            let mut xs = Vec::new();
            for v in args {
                match v {
                    Value::Array(items) => xs.extend(items.iter().filter_map(as_num)),
                    other => xs.push(arith(other)?),
                }
            }
            let pick = xs.into_iter().reduce(if f == Func::Min { f64::min } else { f64::max });
            pick.map_or(Ok(Value::Null), number)?
        }
        Func::Sum => {
            let field = arg(1).map(text);
            let total: f64 = list(a, "sum")?
                .iter()
                .filter_map(|x| match &field {
                    Some(k) => x.get(k.as_str()).and_then(as_num),
                    None => as_num(x),
                })
                .sum();
            number(total)?
        }
        Func::Fixed => {
            let n = arith(&args[1])?.clamp(0.0, 10.0) as usize;
            Value::String(format!("{:.*}", n, arith(a)?))
        }
        Func::Slice => {
            let start = arith(&args[1])? as i64;
            let end = arg(2).map(arith).transpose()?.map(|e| e as i64);
            let cut = |len: usize| {
                let at = |i: i64| if i < 0 { (len as i64 + i).max(0) as usize } else { (i as usize).min(len) };
                let (s, e) = (at(start), end.map_or(len, at));
                (s, e.max(s))
            };
            match a {
                Value::Array(x) => {
                    let (s, e) = cut(x.len());
                    Value::Array(x[s..e].to_vec())
                }
                other => {
                    let chars: Vec<char> = text(other).chars().collect();
                    let (s, e) = cut(chars.len());
                    Value::String(chars[s..e].iter().collect())
                }
            }
        }
        Func::Last => list(a, "last")?.last().cloned().unwrap_or(Value::Null),
        Func::Join => {
            let sep = arg(1).map(text).unwrap_or_else(|| ", ".into());
            checked_text(list(a, "join")?.iter().map(text).collect::<Vec<_>>().join(&sep))?
        }
        Func::Upper => Value::String(text(a).to_uppercase()),
        Func::Mod => {
            let (x, m) = (arith(a)?, arith(&args[1])?);
            number(((x % m) + m) % m)?
        }
        Func::Includes => match a {
            Value::Array(items) => Value::Bool(items.iter().any(|x| binary(Bin::Eq, x, &args[1]).is_ok_and(|v| v == Value::Bool(true)))),
            Value::Null => Value::Bool(false),
            other => Value::Bool(text(other).contains(&text(&args[1]))),
        },
        Func::Keys => Value::Array(a.as_object().map_or_else(Vec::new, |m| m.keys().map(|k| Value::String(k.clone())).collect())),
        Func::Values => Value::Array(a.as_object().map_or_else(Vec::new, |m| m.values().cloned().collect())),
        // Evaluated before the call (lazily, or with a body).
        Func::If | Func::Random | Func::Map | Func::Filter => Value::Null,
        Func::Today => {
            let end = env.today + 86_400.0;
            Value::Array(list(a, "today")?.iter().filter(|x| moment(x).is_some_and(|t| t >= env.today && t < end)).cloned().collect())
        }
        Func::Streak => {
            let days: std::collections::HashSet<i64> = list(a, "streak")?.iter().filter_map(moment).map(|t| ((t - env.today) / 86_400.0).floor() as i64).collect();
            // Today counts once it is done; until then the run that ended yesterday still stands.
            let mut d = if days.contains(&0) { 0 } else { -1 };
            let mut n = 0;
            while days.contains(&d) {
                n += 1;
                d -= 1;
            }
            number(n as f64)?
        }
        Func::Month => {
            use chrono::{Datelike, TimeZone};
            let ym = |t: f64| chrono::Local.timestamp_opt(t as i64, 0).single().map(|d| (d.year(), d.month()));
            let now = ym(env.now);
            Value::Array(list(a, "month")?.iter().filter(|x| moment(x).is_some_and(|t| now.is_some() && ym(t) == now)).cloned().collect())
        }
    })
}

/// `calc`: the calculator engine (os-calc, fend-core in a sandbox) on what a calculator's keys or
/// field typed; the keypad's × ÷ − read as * / -. The result is text ("84", "3.1068559611 mi").
pub fn calc(src: &str) -> Result<String, String> {
    let norm: String = src.chars().map(|c| match c {
        '×' => '*',
        '÷' => '/',
        '−' => '-',
        c => c,
    }).collect();
    match os_calc::eval(&norm, os_calc::TILE_BUDGET) {
        Ok(v) => Ok(v.text),
        Err(os_calc::Error::Timeout) => Err("calc: took too long".into()),
        Err(os_calc::Error::Input) => Err(format!("calc: empty or longer than {} characters", os_calc::MAX_INPUT)),
        Err(os_calc::Error::TooLong) => Err("calc: the result is too long".into()),
        Err(os_calc::Error::Invalid(e)) => Err(format!("calc: {e}")),
    }
}

/// `eval`: arithmetic in a string (what a calculator's keys typed). Numbers, + - * / and × ÷ −,
/// parentheses, unary minus, and % after a number for percent (50% = 0.5). Nothing else.
pub fn arithmetic(src: &str) -> Result<f64, String> {
    if src.chars().count() > EVAL_MAX {
        return Err(format!("eval: longer than {EVAL_MAX} characters"));
    }
    let norm: String = src
        .chars()
        .map(|c| match c {
            '×' | 'x' | 'X' => '*',
            '÷' => '/',
            '−' => '-',
            ',' => '.',
            c => c,
        })
        .filter(|c| !c.is_whitespace())
        .collect();
    if let Some(bad) = norm.chars().find(|c| !(c.is_ascii_digit() || "+-*/().%".contains(*c))) {
        return Err(format!("eval: '{bad}' is not arithmetic"));
    }
    let chars: Vec<char> = norm.chars().collect();
    let mut a = Arith { s: &chars, at: 0, depth: 0 };
    let v = a.sum()?;
    if a.at != chars.len() {
        return Err("eval: incomplete expression".into());
    }
    if v.is_finite() {
        Ok(v)
    } else {
        Err("eval: division by zero".into())
    }
}

struct Arith<'a> {
    s: &'a [char],
    at: usize,
    depth: usize,
}

impl Arith<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.at).copied()
    }

    fn sum(&mut self) -> Result<f64, String> {
        let mut v = self.product()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let r = self.product()?;
            v = if c == '+' { v + r } else { v - r };
        }
        Ok(v)
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.at += 1;
            let r = self.unary()?;
            v = if c == '*' { v * r } else { v / r };
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<f64, String> {
        if self.peek() == Some('-') {
            self.at += 1;
            return Ok(-self.unary()?);
        }
        if self.peek() == Some('+') {
            self.at += 1;
            return self.unary();
        }
        let mut v = self.atom()?;
        while self.peek() == Some('%') {
            self.at += 1;
            v /= 100.0;
        }
        Ok(v)
    }

    fn atom(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('(') => {
                self.depth += 1;
                if self.depth > DEPTH_MAX {
                    return Err("eval: nested too deeply".into());
                }
                self.at += 1;
                let v = self.sum()?;
                if self.peek() != Some(')') {
                    return Err("eval: missing ')'".into());
                }
                self.at += 1;
                self.depth -= 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let start = self.at;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.at += 1;
                }
                let s: String = self.s[start..self.at].iter().collect();
                s.parse().map_err(|_| format!("eval: bad number {s}"))
            }
            _ => Err("eval: incomplete expression".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(src: &str, state: Value) -> Result<Value, String> {
        let data = json!({ "temp": 21.6, "items": ["a", "b"] });
        eval_str(src, &Env::new(&state, &data, 1000.0, 900.0))
    }

    fn v(src: &str) -> Value {
        run(src, json!({ "n": 3, "s": "7", "list": [1, 2, 3], "name": "", "rec": [{ "a": 2, "ts": 950 }, { "a": 5, "ts": 10 }] })).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    #[test]
    fn arithmetic_precedence_and_parentheses() {
        assert_eq!(v("1 + 2 * 3"), json!(7));
        assert_eq!(v("(1 + 2) * 3"), json!(9));
        assert_eq!(v("10 % 4 - -2"), json!(4));
        assert_eq!(v("7 / 2"), json!(3.5));
        assert_eq!(v("0.1 + 0.2"), json!(0.3));
        assert_eq!(v("state.n * 2 + state.s"), json!("67"), "text joins when one side is text");
        assert_eq!(v("state.n * state.s"), json!(21), "numeric text counts in arithmetic");
        assert_eq!(v("state.missing + 1"), json!(1), "null is 0");
        assert_eq!(v("state.missing + 'x'"), json!("x"), "null is empty text");
    }

    /// Days in a row with a record: today counts once it is done, and until then yesterday's run
    /// still stands; a missed day ends it.
    #[test]
    fn streak_counts_local_days_in_a_row() {
        let day = 86_400.0;
        let t0 = 100.0 * day; // the start of today
        let streak = |ts: &[f64]| {
            let state = json!({ "log": ts.iter().map(|t| json!({ "habit": "Run", "ts": t })).collect::<Vec<_>>() });
            eval_str("streak(state.log)", &Env::new(&state, &Value::Null, t0 + 3600.0, t0)).unwrap()
        };
        assert_eq!(streak(&[]), json!(0));
        assert_eq!(streak(&[t0 + 60.0, t0 - day + 5.0, t0 - 2.0 * day + 5.0]), json!(3));
        assert_eq!(streak(&[t0 + 60.0, t0 + 120.0, t0 - day + 5.0]), json!(2), "two marks in a day are one day");
        assert_eq!(streak(&[t0 - day + 5.0, t0 - 2.0 * day + 5.0]), json!(2), "not yet today: yesterday's run");
        assert_eq!(streak(&[t0 + 60.0, t0 - 2.0 * day]), json!(1), "a missed day ends it");
        assert_eq!(streak(&[t0 - 3.0 * day]), json!(0));
        // A habit's own streak out of a shared log.
        let state = json!({ "log": [{ "habit": "Run", "ts": t0 + 1.0 }, { "habit": "Read", "ts": t0 - day }] });
        let env = Env::new(&state, &Value::Null, t0 + 3600.0, t0);
        assert_eq!(eval_str("streak(filter(state.log, x => x.habit == 'Read'))", &env).unwrap(), json!(1));
    }

    #[test]
    fn month_keeps_the_records_of_this_local_month() {
        use chrono::TimeZone;
        let at = |m: u32, d: u32| chrono::Local.with_ymd_and_hms(2026, m, d, 12, 0, 0).unwrap().timestamp() as f64;
        let state = json!({ "x": [{ "amount": 5, "ts": at(12, 1) }, { "amount": 7, "ts": at(12, 20) }, { "amount": 100, "ts": at(11, 30) }] });
        let env = Env::new(&state, &Value::Null, at(12, 5), at(12, 5) - 43_200.0);
        assert_eq!(eval_str("sum(month(state.x), 'amount')", &env).unwrap(), json!(12));
        assert_eq!(eval_str("len(month(state.missing))", &env).unwrap(), json!(0));
    }

    #[test]
    fn calc_runs_the_calculator_engine() {
        assert_eq!(v("calc('12×7')"), json!("84"));
        assert_eq!(v("calc('20% of 340')"), json!("68"));
        assert!(v("calc('5 km to mi')").as_str().unwrap().ends_with(" mi"));
        assert_eq!(v("calc(state.missing)"), Value::Null);
        assert!(run("calc('firefox')", json!({})).is_err());
        assert!(run("calc('200000!')", json!({})).unwrap_err().contains("too long"));
    }

    #[test]
    fn comparisons_logic_and_conditions() {
        assert_eq!(v("state.n > 2 && state.n <= 3"), json!(true));
        assert_eq!(v("state.s == 7"), json!(true));
        assert_eq!(v("'b' > 'a'"), json!(true));
        assert_eq!(v("!state.name"), json!(true));
        assert_eq!(v("state.name || 'Anon'"), json!("Anon"));
        assert_eq!(v("state.n && 'yes'"), json!("yes"));
        assert_eq!(v("state.n > 5 ? 'big' : state.n > 2 ? 'mid' : 'small'"), json!("mid"));
    }

    #[test]
    fn references_and_indexes() {
        assert_eq!(v("state.list[0] + state.list[-1]"), json!(4));
        assert_eq!(v("data.temp"), json!(21.6));
        assert_eq!(v("data.items[1]"), json!("b"));
        assert_eq!(v("state.rec[0].a"), json!(2));
        assert_eq!(v("last(state.rec).a"), json!(5));
        assert_eq!(v("state.nothing.deeper[3]"), Value::Null);
        assert_eq!(v("now"), json!(1000));
    }

    #[test]
    fn functions() {
        assert_eq!(v("eval('12×(3+4)/2')"), json!(42));
        assert_eq!(v("eval('200*10%')"), json!(20));
        assert_eq!(v("eval('-3 + 1.5')"), json!(-1.5));
        assert_eq!(v("eval(state.empty)"), Value::Null);
        assert_eq!(v("len(state.list) + len('abc') + len(state.none)"), json!(6));
        assert_eq!(v("round(2.345, 2)"), json!(2.35));
        assert_eq!(v("fixed(2, 2)"), json!("2.00"));
        assert_eq!(v("max(state.list) + min(4, 9)"), json!(7));
        assert_eq!(v("sum(state.list) + sum(state.rec, 'a')"), json!(13));
        assert_eq!(v("slice('12345', 0, -1)"), json!("1234"));
        assert_eq!(v("slice(state.list, 1)"), json!([2, 3]));
        assert_eq!(v("join(data.items, '+')"), json!("a+b"));
        assert_eq!(v("upper('abc') + str(5) + num('4')"), json!("ABC54"));
        assert_eq!(v("len(today(state.rec))"), json!(1));
        assert_eq!(v("floor(abs(-2.5))"), json!(2));
    }

    #[test]
    fn conditions_lists_and_objects() {
        assert_eq!(v("if(state.n > 2, 'big', 1 / 0)"), json!("big"), "only the branch taken runs");
        assert_eq!(v("if(state.none, 1, 2)"), json!(2));
        assert_eq!(v("mod(-1, 20) + mod(21, 20)"), json!(20));
        assert_eq!(v("includes(state.list, 2) && includes('snake', 'na') && !includes(state.list, 9)"), json!(true));
        assert_eq!(v("includes(state.rec, state.rec[0])"), json!(true));
        assert_eq!(v("keys(state.rec[0])"), json!(["a", "ts"]));
        assert_eq!(v("sum(values(state.rec[0]))"), json!(952));
        assert_eq!(v("map(state.list, x => x * 2)"), json!([2, 4, 6]));
        assert_eq!(v("filter(state.list, x => x != 2)"), json!([1, 3]));
        assert_eq!(v("map(filter(state.rec, r => r.a > 3), r => r.ts)"), json!([10]));
        assert_eq!(v("map(state.list, x => map([10, 20], y => x + y))"), json!([[11, 21], [12, 22], [13, 23]]), "nested names");
        assert_eq!(v("len(filter(state.list, x => x > state.n - 2))"), json!(2), "the body reads the state");
        assert!(parse("map(state.list, 2)").unwrap_err().contains("=>"));
        assert!(parse("x").is_err(), "a name exists only inside its body");
    }

    #[test]
    fn random_is_seeded_by_the_moment() {
        let (st, data) = (json!({}), Value::Null);
        let one = |now: f64, src: &str| eval_str(src, &Env::new(&st, &data, now, 0.0)).unwrap();
        assert_eq!(one(1000.0, "random(1000000)"), one(1000.0, "random(1000000)"));
        assert_ne!(one(1000.0, "random(1000000)"), one(1000.5, "random(1000000)"));
        for i in 0..50 {
            let r = one(i as f64, "random()").as_f64().unwrap();
            assert!((0.0..1.0).contains(&r));
            let n = one(i as f64, "random(3)").as_i64().unwrap();
            assert!((0..3).contains(&n));
            let n = one(i as f64, "random(5, 6)").as_i64().unwrap();
            assert!((5..=6).contains(&n));
        }
        assert_ne!(one(1.0, "random() == random()"), json!(true), "each call draws anew");
    }

    #[test]
    fn eval_is_arithmetic_only() {
        for bad in ["state.n", "1+", "2**3", "(1", "abc", "1;2", "1/0"] {
            assert!(run(&format!("eval('{bad}')"), json!({ "n": 1 })).is_err(), "{bad}");
        }
        assert!(run(&format!("eval('{}')", "1+".repeat(150)), json!({})).is_err());
    }

    #[test]
    fn bad_expressions_are_rejected_with_a_reason() {
        for (src, why) in [
            ("1 +", "ends too early"),
            ("foo(1)", "unknown name"),
            ("x", "unknown name"),
            ("'open", "unclosed"),
            ("1 2", "unexpected"),
            ("round()", "takes"),
            ("state.n = 2", "unexpected '='"),
            ("$HOME", "unexpected '$'"),
        ] {
            let e = parse(src).unwrap_err();
            assert!(e.contains(why), "{src}: {e}");
        }
        assert!(parse(&"(".repeat(40)).unwrap_err().contains("deeply"));
        assert!(parse(&"1+".repeat(300)).unwrap_err().contains("longer"));
        assert!(run("1 / 0", json!({})).is_err());
        assert!(run("'a' * 2", json!({})).is_err());
        assert!(parse("= state.n + 1").is_ok(), "a leading = is allowed");
    }

    #[test]
    fn truthiness_and_text() {
        for (x, t) in [(json!(null), false), (json!(0), false), (json!(""), false), (json!([]), false), (json!({}), false), (json!("0"), true), (json!([0]), true)] {
            assert_eq!(truthy(&x), t, "{x}");
        }
        assert_eq!(text(&json!(3.0)), "3");
        assert_eq!(text(&json!(null)), "");
    }
}
