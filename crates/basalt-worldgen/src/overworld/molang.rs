//! The part of Molang that vanilla feature data uses. Anything else fails to parse, and whatever
//! uses it isn't loaded.

/// What an expression can ask about.
#[derive(Default)]
pub struct Env<'a> {
    pub biome_tags: &'a [String],
    pub origin: [f32; 3],
    pub world: [f32; 3],
    /// `query.noise(x, z)`.
    pub noise: Option<&'a dyn Fn(f32, f32) -> f32>,
    /// The source of `math.random`.
    pub random: Option<&'a mut dyn FnMut() -> f32>,
    /// `query.heightmap(x, z)` and `query.above_top_solid(x, z)` of a block column. They read 0
    /// where no world is at hand.
    pub height: Option<&'a mut dyn FnMut(Height, i32, i32) -> i32>,
}

/// Which height of a column a query asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Height {
    Map,
    AboveTopSolid,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f32),
    Tag(String),
    Origin(usize),
    World(usize),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Ceil(Box<Expr>),
    Floor(Box<Expr>),
    Random(Box<Expr>, Box<Expr>),
    Noise(Box<Expr>, Box<Expr>),
    Max(Box<Expr>, Box<Expr>),
    Min(Box<Expr>, Box<Expr>),
    Height(Height, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Equal,
    NotEqual,
    LessEqual,
    GreaterEqual,
    Less,
    Greater,
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// Operators by precedence, loosest first. Longer tokens come first within a level.
const LEVELS: [&[(&str, Op)]; 6] = [
    &[("||", Op::Or)],
    &[("&&", Op::And)],
    &[("==", Op::Equal), ("!=", Op::NotEqual)],
    &[("<=", Op::LessEqual), (">=", Op::GreaterEqual), ("<", Op::Less), (">", Op::Greater)],
    &[("+", Op::Add), ("-", Op::Subtract)],
    &[("*", Op::Multiply), ("/", Op::Divide)],
];

fn truth(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

impl Expr {
    pub fn eval(&self, env: &mut Env<'_>) -> f32 {
        match self {
            Self::Number(value) => *value,
            Self::Tag(tag) => truth(env.biome_tags.iter().any(|t| t == tag)),
            Self::Origin(axis) => env.origin[*axis],
            Self::World(axis) => env.world[*axis],
            Self::Negate(inner) => -inner.eval(env),
            Self::Not(inner) => truth(inner.eval(env) == 0.0),
            Self::Binary(op, left, right) => {
                let l = left.eval(env);
                match op {
                    Op::And => truth(l != 0.0 && right.eval(env) != 0.0),
                    Op::Or => truth(l != 0.0 || right.eval(env) != 0.0),
                    _ => apply(*op, l, right.eval(env)),
                }
            }
            Self::Conditional(test, yes, no) => {
                if test.eval(env) != 0.0 {
                    yes.eval(env)
                } else {
                    no.eval(env)
                }
            }
            Self::Ceil(inner) => f64::from(inner.eval(env)).ceil() as f32,
            Self::Floor(inner) => f64::from(inner.eval(env)).floor() as f32,
            Self::Random(low, high) => {
                let (low, high) = (low.eval(env), high.eval(env));
                let roll = env.random.as_mut().map_or(0.0, |random| random());
                // The bounds swap when they're the wrong way round, and each is weighed on its own.
                let (low, high) = if low > high { (high, low) } else { (low, high) };
                (1.0 - roll) * low + high * roll
            }
            Self::Noise(x, z) => {
                let Some(noise) = env.noise else { return 0.0 };
                let (x, z) = (x.eval(env), z.eval(env));
                noise(x, z)
            }
            Self::Max(a, b) => a.eval(env).max(b.eval(env)),
            Self::Min(a, b) => a.eval(env).min(b.eval(env)),
            Self::Height(kind, x, z) => {
                // The arguments are block coordinates, floored to a column.
                let (x, z) = (f64::from(x.eval(env)).floor(), f64::from(z.eval(env)).floor());
                env.height.as_mut().map_or(0.0, |height| height(*kind, x as i32, z as i32) as f32)
            }
        }
    }
}

fn apply(op: Op, l: f32, r: f32) -> f32 {
    match op {
        Op::Add => l + r,
        Op::Subtract => l - r,
        Op::Multiply => l * r,
        Op::Divide if r == 0.0 => 0.0,
        Op::Divide => l / r,
        Op::Equal => truth(l == r),
        Op::NotEqual => truth(l != r),
        Op::Less => truth(l < r),
        Op::LessEqual => truth(l <= r),
        Op::Greater => truth(l > r),
        Op::GreaterEqual => truth(l >= r),
        Op::And | Op::Or => 0.0,
    }
}

/// Parses an expression. `variable.is_legacy` reads as 0, its value in new worlds.
pub fn parse(source: &str) -> Result<Expr, String> {
    let text = source.to_lowercase();
    let mut parser = Parser { text: &text, at: 0 };
    let expression = parser.ternary()?;
    parser.space();
    if parser.at != text.len() {
        return Err(format!("molang {source:?}: unexpected {:?}", &text[parser.at..]));
    }
    Ok(expression)
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start_matches([' ', '\t', '\n']).len();
    }

    fn eat(&mut self, token: &str) -> bool {
        self.space();
        let found = self.text[self.at..].starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) { Ok(()) } else { Err(format!("molang: missing {token:?}")) }
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let test = self.binary(0)?;
        if !self.eat("?") {
            return Ok(test);
        }
        let yes = self.ternary()?;
        self.expect(":")?;
        let no = self.ternary()?;
        Ok(Expr::Conditional(Box::new(test), Box::new(yes), Box::new(no)))
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        let Some(operators) = LEVELS.get(level) else { return self.unary() };
        let mut left = self.binary(level + 1)?;
        loop {
            let found = operators.iter().find(|(token, _)| self.eat(token));
            let Some(&(_, op)) = found else { return Ok(left) };
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn call(&mut self) -> Result<(Box<Expr>, Box<Expr>), String> {
        let first = self.ternary()?;
        self.expect(",")?;
        let second = self.ternary()?;
        self.expect(")")?;
        Ok((Box::new(first), Box::new(second)))
    }

    fn single(&mut self) -> Result<Box<Expr>, String> {
        let inner = self.ternary()?;
        self.expect(")")?;
        Ok(Box::new(inner))
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Ok(Expr::Negate(Box::new(self.unary()?)));
        }
        if self.eat("(") {
            return Ok(*self.single()?);
        }
        if self.eat("query.has_biome_tag(") {
            return self.tag();
        }
        if self.eat("variable.is_legacy") || self.eat("v.is_legacy") {
            return Ok(Expr::Number(0.0));
        }
        for (axis, name) in ["x", "y", "z"].iter().enumerate() {
            let (long, short) = (format!("variable.origin{name}"), format!("v.origin{name}"));
            if self.eat(&long) || self.eat(&short) {
                return Ok(Expr::Origin(axis));
            }
            let (long, short) = (format!("variable.world{name}"), format!("v.world{name}"));
            if self.eat(&long) || self.eat(&short) {
                return Ok(Expr::World(axis));
            }
        }
        if self.eat("math.ceil(") {
            return Ok(Expr::Ceil(self.single()?));
        }
        if self.eat("math.floor(") {
            return Ok(Expr::Floor(self.single()?));
        }
        if self.eat("math.random(") {
            let (low, high) = self.call()?;
            return Ok(Expr::Random(low, high));
        }
        if self.eat("query.noise(") {
            let (x, z) = self.call()?;
            return Ok(Expr::Noise(x, z));
        }
        if self.eat("math.max(") {
            let (a, b) = self.call()?;
            return Ok(Expr::Max(a, b));
        }
        if self.eat("math.min(") {
            let (a, b) = self.call()?;
            return Ok(Expr::Min(a, b));
        }
        let heights =
            [("query.heightmap(", Height::Map), ("query.above_top_solid(", Height::AboveTopSolid)];
        for (name, kind) in heights {
            if self.eat(name) {
                let (x, z) = self.call()?;
                return Ok(Expr::Height(kind, x, z));
            }
        }
        self.number()
    }

    fn tag(&mut self) -> Result<Expr, String> {
        self.space();
        let rest = &self.text[self.at..];
        let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'));
        let quote = quote.ok_or("molang: has_biome_tag wants a string")?;
        let end = rest[1..].find(quote).ok_or("molang: unterminated string")?;
        let tag = rest[1..=end].to_string();
        self.at += end + 2;
        self.expect(")")?;
        Ok(Expr::Tag(tag))
    }

    fn number(&mut self) -> Result<Expr, String> {
        self.space();
        let rest = &self.text[self.at..];
        let length = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
        let value = rest[..length].parse().map_err(|_| format!("molang: can't read {rest:?}"))?;
        self.at += length;
        Ok(Expr::Number(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(source: &str) -> f32 {
        parse(source).unwrap().eval(&mut Env::default())
    }

    #[test]
    fn arithmetic_follows_precedence() {
        assert_eq!(eval("1 + 2 * 3"), 7.0);
        assert_eq!(eval("(1 + 2) * 3"), 9.0);
        assert_eq!(eval("10 - 4 - 3"), 3.0);
        assert_eq!(eval("-2 * 3"), -6.0);
    }

    #[test]
    fn division_by_zero_is_zero() {
        assert_eq!(eval("5 / 0"), 0.0);
    }

    #[test]
    fn comparisons_and_conditionals() {
        assert_eq!(eval("2 >= 2"), 1.0);
        assert_eq!(eval("1 > 2 ? 5 : 6"), 6.0);
        assert_eq!(eval("!0 && 1"), 1.0);
    }

    #[test]
    fn legacy_flag_is_off() {
        assert_eq!(eval("variable.is_legacy ? 0.0 : 100.0"), 100.0);
    }

    #[test]
    fn names_are_case_insensitive() {
        assert_eq!(eval("Math.Ceil(1.2)"), 2.0);
    }

    #[test]
    fn random_scales_its_draw() {
        let expression = parse("Math.Random(10, 20)").unwrap();
        let mut draw = || 0.5;
        let mut env = Env { random: Some(&mut draw), ..Env::default() };
        assert_eq!(expression.eval(&mut env), 15.0);
    }

    #[test]
    fn biome_tags_are_read() {
        let tags = vec!["forest".to_string()];
        let expression = parse("query.has_biome_tag('forest')").unwrap();
        assert_eq!(expression.eval(&mut Env { biome_tags: &tags, ..Env::default() }), 1.0);
    }

    #[test]
    fn heights_are_read_at_the_floored_column() {
        let source = "math.max(query.above_top_solid(variable.worldx, variable.worldz), \
                      query.heightmap(variable.worldx, variable.worldz) - 4)";
        let expression = parse(source).unwrap();
        let mut height = |kind: Height, x: i32, z: i32| match kind {
            Height::Map => 70 + x,
            Height::AboveTopSolid => 60 + z,
        };
        let world = [-0.5, 0.0, 2.0];
        let mut env = Env { world, height: Some(&mut height), ..Env::default() };
        assert_eq!(expression.eval(&mut env), 65.0);
        assert_eq!(expression.eval(&mut Env::default()), 0.0);
        assert_eq!(eval("math.min(3, 2)"), 2.0);
    }

    #[test]
    fn unknown_input_fails() {
        assert!(parse("query.unknown(1)").is_err());
        assert!(parse("1 +").is_err());
    }

    #[test]
    fn every_vanilla_rule_expression_parses_or_is_a_position_query() {
        {
            let source = "(query.noise((variable.originx + 8) / 200.0, (variable.originz + 8) / 200.0) < -0.8) ? 15 : 5";
            assert!(parse(source).is_ok());
        }
    }
}
