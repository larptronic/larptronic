//! Parameter tables (§6.2): named expressions with units, evaluated in
//! dependency order with cycle detection. Lengths are held in mm, angles in rad.

use std::collections::BTreeMap;

/// A number with a dimension: powers of length and angle (e.g. mm² is len 2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub v: f64,
    pub len: i8,
    pub ang: i8,
}

impl Value {
    pub fn scalar(v: f64) -> Self {
        Value { v, len: 0, ang: 0 }
    }
    pub fn mm(v: f64) -> Self {
        Value { v, len: 1, ang: 0 }
    }
    pub fn rad(v: f64) -> Self {
        Value { v, len: 0, ang: 1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParamError {
    Parse(String),
    UnknownName(String),
    /// The names on the cycle, starting and ending at the same parameter.
    Cycle(Vec<String>),
    /// `+`/`-` between different dimensions, e.g. `10 mm + 5 deg`.
    DimensionMismatch,
    /// A parameter it uses failed to evaluate.
    Depends(String),
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ParamTable {
    /// Name → expression source, e.g. `"width" → "2 * wall + 40 mm"`.
    pub exprs: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
enum Expr {
    Num(Value),
    Name(String),
    Neg(Box<Expr>),
    Bin(u8, Box<Expr>, Box<Expr>),
}

impl ParamTable {
    pub fn set(&mut self, name: &str, expr: &str) {
        self.exprs.insert(name.to_string(), expr.to_string());
    }

    /// Evaluates every parameter. Each failure is reported under its own name;
    /// parameters that use a failed one report `Depends`.
    pub fn eval(&self) -> (BTreeMap<String, Value>, BTreeMap<String, ParamError>) {
        let mut asts = BTreeMap::new();
        let mut errors = BTreeMap::new();
        for (name, src) in &self.exprs {
            match parse(src) {
                Ok(e) => {
                    asts.insert(name.as_str(), e);
                }
                Err(e) => {
                    errors.insert(name.clone(), e);
                }
            }
        }
        // Depth-first topological evaluation; `on_path` finds cycles.
        let mut values = BTreeMap::new();
        let names: Vec<&str> = self.exprs.keys().map(|s| s.as_str()).collect();
        for name in names {
            let mut path = Vec::new();
            visit(name, &asts, &mut values, &mut errors, &mut path);
        }
        (values, errors)
    }
}

fn visit(
    name: &str,
    asts: &BTreeMap<&str, Expr>,
    values: &mut BTreeMap<String, Value>,
    errors: &mut BTreeMap<String, ParamError>,
    path: &mut Vec<String>,
) {
    if values.contains_key(name) || errors.contains_key(name) {
        return;
    }
    if let Some(i) = path.iter().position(|p| p == name) {
        let mut cycle = path[i..].to_vec();
        cycle.push(name.to_string());
        for n in &path[i..] {
            errors.insert(n.clone(), ParamError::Cycle(cycle.clone()));
        }
        return;
    }
    let Some(ast) = asts.get(name) else { return };
    let mut deps = Vec::new();
    names_in(ast, &mut deps);
    path.push(name.to_string());
    for d in &deps {
        if asts.contains_key(d.as_str()) {
            visit(d, asts, values, errors, path);
        }
    }
    path.pop();
    if errors.contains_key(name) {
        return; // marked as part of a cycle while visiting its deps
    }
    let r = eval_expr(ast, &|n| match values.get(n) {
        Some(v) => Ok(*v),
        None if errors.contains_key(n) => Err(ParamError::Depends(n.to_string())),
        None => Err(ParamError::UnknownName(n.to_string())),
    });
    match r {
        Ok(v) => {
            values.insert(name.to_string(), v);
        }
        Err(e) => {
            errors.insert(name.to_string(), e);
        }
    }
}

fn names_in(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Num(_) => {}
        Expr::Name(n) => out.push(n.clone()),
        Expr::Neg(a) => names_in(a, out),
        Expr::Bin(_, a, b) => {
            names_in(a, out);
            names_in(b, out);
        }
    }
}

fn eval_expr(
    e: &Expr,
    lookup: &dyn Fn(&str) -> Result<Value, ParamError>,
) -> Result<Value, ParamError> {
    Ok(match e {
        Expr::Num(v) => *v,
        Expr::Name(n) => lookup(n)?,
        Expr::Neg(a) => {
            let a = eval_expr(a, lookup)?;
            Value { v: -a.v, ..a }
        }
        Expr::Bin(op, a, b) => {
            let (a, b) = (eval_expr(a, lookup)?, eval_expr(b, lookup)?);
            match op {
                b'+' | b'-' => {
                    if (a.len, a.ang) != (b.len, b.ang) {
                        return Err(ParamError::DimensionMismatch);
                    }
                    let v = if *op == b'+' { a.v + b.v } else { a.v - b.v };
                    Value { v, ..a }
                }
                b'*' => Value {
                    v: a.v * b.v,
                    len: a.len + b.len,
                    ang: a.ang + b.ang,
                },
                _ => Value {
                    v: a.v / b.v,
                    len: a.len - b.len,
                    ang: a.ang - b.ang,
                },
            }
        }
    })
}

/// Parses `expr := term (('+'|'-') term)*`, `term := unary (('*'|'/') unary)*`,
/// `unary := '-' unary | atom`, `atom := number unit? | name | '(' expr ')'`.
/// Evaluates an expression against already evaluated parameters.
pub fn eval_with(src: &str, values: &BTreeMap<String, Value>) -> Result<Value, ParamError> {
    eval_expr(&parse(src)?, &|n| {
        values
            .get(n)
            .copied()
            .ok_or_else(|| ParamError::UnknownName(n.to_string()))
    })
}

pub fn parse_value(src: &str) -> Result<Value, ParamError> {
    eval_expr(&parse(src)?, &|n| {
        Err(ParamError::UnknownName(n.to_string()))
    })
}

fn parse(src: &str) -> Result<Expr, ParamError> {
    let toks = lex(src)?;
    let mut p = Parser { toks, i: 0 };
    let e = p.expr()?;
    if p.i != p.toks.len() {
        return Err(ParamError::Parse(format!("unexpected {:?}", p.toks[p.i])));
    }
    Ok(e)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(u8),
}

fn lex(src: &str) -> Result<Vec<Tok>, ParamError> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == b'.' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len()
                && (b[i] == b'e' || b[i] == b'E')
                && b.get(i + 1)
                    .is_some_and(|d| d.is_ascii_digit() || *d == b'-')
            {
                i += 2;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let n = src[s..i]
                .parse::<f64>()
                .map_err(|_| ParamError::Parse(format!("bad number {}", &src[s..i])))?;
            out.push(Tok::Num(n));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(src[s..i].to_string()));
        } else if b"+-*/()".contains(&c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return Err(ParamError::Parse(format!("unexpected '{}'", c as char)));
        }
    }
    Ok(out)
}

fn unit(name: &str) -> Option<Value> {
    use std::f64::consts::PI;
    Some(match name {
        "mm" => Value::mm(1.0),
        "cm" => Value::mm(10.0),
        "m" => Value::mm(1000.0),
        "in" => Value::mm(25.4),
        "deg" => Value::rad(PI / 180.0),
        "rad" => Value::rad(1.0),
        _ => return None,
    })
}

struct Parser {
    toks: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek_op(&self) -> Option<u8> {
        match self.toks.get(self.i) {
            Some(Tok::Op(o)) => Some(*o),
            _ => None,
        }
    }
    fn expr(&mut self) -> Result<Expr, ParamError> {
        let mut a = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek_op() {
            self.i += 1;
            a = Expr::Bin(op, Box::new(a), Box::new(self.term()?));
        }
        Ok(a)
    }
    fn term(&mut self) -> Result<Expr, ParamError> {
        let mut a = self.unary()?;
        while let Some(op @ (b'*' | b'/')) = self.peek_op() {
            self.i += 1;
            a = Expr::Bin(op, Box::new(a), Box::new(self.unary()?));
        }
        Ok(a)
    }
    fn unary(&mut self) -> Result<Expr, ParamError> {
        if self.peek_op() == Some(b'-') {
            self.i += 1;
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, ParamError> {
        let t = self
            .toks
            .get(self.i)
            .cloned()
            .ok_or_else(|| ParamError::Parse("unexpected end".into()))?;
        self.i += 1;
        match t {
            Tok::Num(n) => {
                // A unit right after a number scales it: `40 mm`, `2.5deg`.
                if let Some(Tok::Ident(u)) = self.toks.get(self.i)
                    && let Some(uv) = unit(u)
                {
                    self.i += 1;
                    return Ok(Expr::Num(Value { v: n * uv.v, ..uv }));
                }
                Ok(Expr::Num(Value::scalar(n)))
            }
            Tok::Ident(n) => Ok(match unit(&n) {
                Some(u) => Expr::Num(u),
                None => Expr::Name(n),
            }),
            Tok::Op(b'(') => {
                let e = self.expr()?;
                if self.peek_op() != Some(b')') {
                    return Err(ParamError::Parse("missing ')'".into()));
                }
                self.i += 1;
                Ok(e)
            }
            Tok::Op(o) => Err(ParamError::Parse(format!("unexpected '{}'", o as char))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(&str, &str)]) -> ParamTable {
        let mut t = ParamTable::default();
        for (n, e) in rows {
            t.set(n, e);
        }
        t
    }

    #[test]
    fn units_and_precedence() {
        assert_eq!(parse_value("2 cm + 3 * 4 mm").unwrap(), Value::mm(32.0));
        assert_eq!(parse_value("-(1 in) / 2").unwrap(), Value::mm(-12.7));
        let a = parse_value("90deg").unwrap();
        assert!((a.v - std::f64::consts::FRAC_PI_2).abs() < 1e-15 && a.ang == 1);
        assert_eq!(parse_value("10 mm * 2 mm").unwrap().len, 2);
        assert_eq!(
            parse_value("10 mm + 1 deg"),
            Err(ParamError::DimensionMismatch)
        );
        assert!(matches!(parse_value("3 +"), Err(ParamError::Parse(_))));
        assert!(matches!(parse_value("(3"), Err(ParamError::Parse(_))));
    }

    #[test]
    fn evaluates_in_dependency_order() {
        let t = table(&[
            ("width", "2 * wall + inner"),
            ("wall", "2 mm"),
            ("inner", "40 mm"),
            ("half", "width / 2"),
        ]);
        let (v, e) = t.eval();
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(v["width"], Value::mm(44.0));
        assert_eq!(v["half"], Value::mm(22.0));
    }

    #[test]
    fn cycles_unknown_names_and_dependents_are_reported() {
        let t = table(&[
            ("a", "b + 1 mm"),
            ("b", "a"),
            ("c", "a * 2"),
            ("d", "nope"),
            ("e", "1 mm"),
            ("f", "e +"),
        ]);
        let (v, e) = t.eval();
        assert_eq!(
            e["a"],
            ParamError::Cycle(vec!["a".into(), "b".into(), "a".into()])
        );
        assert!(matches!(e["b"], ParamError::Cycle(_)));
        assert_eq!(e["c"], ParamError::Depends("a".into()));
        assert_eq!(e["d"], ParamError::UnknownName("nope".into()));
        assert!(matches!(e["f"], ParamError::Parse(_)));
        assert_eq!(v.len(), 1);
        assert_eq!(v["e"], Value::mm(1.0));
    }
}
