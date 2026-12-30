//! A small document tree with the CSS selectors that tracker definitions use. They include
//! `:contains()` and `:has()`, which ordinary selector libraries leave out.
use super::*;

#[derive(Default)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    text: Option<String>,
    children: Vec<usize>,
    parent: Option<usize>,
}
/// Node 0 is the document itself.
pub struct Dom {
    nodes: Vec<Node>,
}
#[derive(Debug)]
enum Part {
    Any,
    Never,
    Tag(String),
    Attr(String, char, String, bool),
    Not(List),
    Is(List),
    Has(List),
    Contains(String),
    /// Position a·n+b, counted from the end, and among the same tag only.
    Nth(i64, i64, bool, bool),
    Empty,
    Root,
}
/// Compounds from left to right, each with the combinator before it.
#[derive(Debug)]
struct Complex(Vec<(char, Vec<Part>)>);
type List = Vec<Complex>;
pub struct Selector(List);

pub fn html(source: &str) -> Dom {
    let doc = scraper::Html::parse_document(source);
    let mut dom = Dom { nodes: vec![Node::default()] };
    let mut todo = vec![(doc.tree.root(), 0)];
    while let Some((from, to)) = todo.pop() {
        for child in from.children() {
            let mut node = Node { parent: Some(to), ..Node::default() };
            match child.value() {
                scraper::Node::Element(e) => {
                    node.name = e.name().to_owned();
                    node.attrs = e.attrs().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                }
                scraper::Node::Text(t) => node.text = Some(t.to_string()),
                _ => continue,
            }
            let id = dom.push(node);
            todo.push((child, id));
        }
    }
    dom
}
pub fn xml(source: &str) -> Result<Dom> {
    let options = roxmltree::ParsingOptions { nodes_limit: 150000, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(source.trim_start_matches('\u{feff}').trim_start(), options)?;
    let mut dom = Dom { nodes: vec![Node::default()] };
    let mut todo = vec![(doc.root(), 0)];
    while let Some((from, to)) = todo.pop() {
        for child in from.children() {
            let mut node = Node { parent: Some(to), ..Node::default() };
            if child.is_element() {
                node.name = child.tag_name().name().to_owned();
                node.attrs = child.attributes().map(|a| (a.name().to_owned(), a.value().to_owned())).collect();
            } else if child.is_text() {
                node.text = child.text().map(str::to_owned);
            } else {
                continue;
            }
            let id = dom.push(node);
            todo.push((child, id));
        }
    }
    Ok(dom)
}
impl Dom {
    fn push(&mut self, node: Node) -> usize {
        let id = self.nodes.len();
        if let Some(parent) = node.parent {
            self.nodes[parent].children.push(id);
        }
        self.nodes.push(node);
        id
    }
    fn is_element(&self, id: usize) -> bool {
        id != 0 && self.nodes[id].text.is_none()
    }
    pub fn name(&self, id: usize) -> &str {
        &self.nodes[id].name
    }
    pub fn attr(&self, id: usize, name: &str) -> Option<&str> {
        self.nodes[id].attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    /// A node and everything below it, in document order.
    fn walk(&self, id: usize) -> Vec<usize> {
        let mut out = vec![];
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            out.push(id);
            todo.extend(self.nodes[id].children.iter().rev());
        }
        out
    }
    pub fn text(&self, id: usize) -> String {
        self.walk(id).into_iter().filter_map(|n| self.nodes[n].text.as_deref()).collect()
    }
    pub fn text_without(&self, id: usize, skip: &[usize]) -> String {
        let mut out = String::new();
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            if !skip.contains(&id) {
                out.push_str(self.nodes[id].text.as_deref().unwrap_or_default());
                todo.extend(self.nodes[id].children.iter().rev());
            }
        }
        out
    }
    pub fn detach(&mut self, id: usize) {
        if let Some(parent) = self.nodes[id].parent.take() {
            self.nodes[parent].children.retain(|n| *n != id);
        }
    }
    /// Moves the content of one element to the end of another.
    pub fn absorb(&mut self, into: usize, from: usize) {
        let children = std::mem::take(&mut self.nodes[from].children);
        for child in &children {
            self.nodes[*child].parent = Some(into);
        }
        self.nodes[into].children.extend(children);
        self.detach(from);
    }
    pub fn children(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[id].children.iter().copied().filter(|n| self.is_element(*n))
    }
    fn siblings(&self, id: usize) -> Vec<usize> {
        self.nodes[id].parent.map_or(vec![id], |p| self.children(p).collect())
    }
    /// The element before this one, or the parent's when it is the first.
    pub fn before(&self, id: usize) -> Option<usize> {
        let all = self.siblings(id);
        let at = all.iter().position(|n| *n == id)?;
        at.checked_sub(1).map(|n| all[n])
    }
    pub fn parent(&self, id: usize) -> Option<usize> {
        self.nodes[id].parent.filter(|n| *n != 0)
    }
    pub fn select(&self, under: usize, selector: &Selector) -> Vec<usize> {
        self.walk(under)
            .into_iter()
            .skip(1)
            .filter(|n| self.is_element(*n) && self.any(*n, &selector.0, None))
            .collect()
    }
    pub fn first(&self, under: usize, selector: &Selector) -> Option<usize> {
        self.walk(under)
            .into_iter()
            .skip(1)
            .find(|n| self.is_element(*n) && self.any(*n, &selector.0, None))
    }
    pub fn matches(&self, id: usize, selector: &Selector) -> bool {
        self.is_element(id) && self.any(id, &selector.0, None)
    }
    fn any(&self, id: usize, list: &List, scope: Option<usize>) -> bool {
        list.iter().any(|c| self.complex(id, &c.0, scope))
    }
    /// With a scope, the first combinator says how the match relates to it.
    fn complex(&self, id: usize, parts: &[(char, Vec<Part>)], scope: Option<usize>) -> bool {
        let Some(((link, compound), rest)) = parts.split_last() else { return false };
        if !compound.iter().all(|p| self.part(id, p)) {
            return false;
        }
        let ok = |n: usize| if rest.is_empty() { Some(n) == scope } else { self.complex(n, rest, scope) };
        if rest.is_empty() && scope.is_none() {
            return true;
        }
        match link {
            '>' => self.nodes[id].parent.is_some_and(|p| p != 0 && ok(p)),
            '+' => self.before(id).is_some_and(ok),
            '~' => self.siblings(id).into_iter().take_while(|n| *n != id).any(ok),
            _ => {
                let mut up = self.nodes[id].parent;
                while let Some(n) = up {
                    if n != 0 && ok(n) {
                        return true;
                    }
                    up = self.nodes[n].parent;
                }
                false
            }
        }
    }
    fn part(&self, id: usize, part: &Part) -> bool {
        let node = &self.nodes[id];
        match part {
            Part::Any => true,
            Part::Never => false,
            Part::Tag(name) => node.name.eq_ignore_ascii_case(name),
            Part::Attr(name, op, want, fold) => self.attr(id, name).is_some_and(|have| {
                let (have, want) = if *fold {
                    (have.to_lowercase(), want.to_lowercase())
                } else {
                    (have.to_owned(), want.clone())
                };
                match op {
                    '=' => have == want,
                    '!' => have != want,
                    '~' => have.split_whitespace().any(|w| w == want),
                    '|' => have == want || have.strip_prefix(&want).is_some_and(|r| r.starts_with('-')),
                    '^' => !want.is_empty() && have.starts_with(&want),
                    '$' => !want.is_empty() && have.ends_with(&want),
                    '*' => !want.is_empty() && have.contains(&want),
                    _ => true,
                }
            }) || *op == '!' && self.attr(id, name).is_none(),
            Part::Not(list) => !self.any(id, list, None),
            Part::Is(list) => self.any(id, list, None),
            Part::Has(list) => list.iter().any(|c| {
                let near = matches!(c.0.first(), Some(('+' | '~', _)));
                let from = if near { node.parent.unwrap_or(id) } else { id };
                self.walk(from).into_iter().skip(1).any(|n| self.is_element(n) && self.complex(n, &c.0, Some(id)))
            }),
            Part::Contains(text) => self.text(id).contains(text.as_str()),
            Part::Nth(a, b, last, same) => {
                let mut all = self.siblings(id);
                if *same {
                    all.retain(|n| self.nodes[*n].name == node.name);
                }
                if *last {
                    all.reverse();
                }
                let at = all.iter().position(|n| *n == id).map_or(0, |n| n as i64 + 1);
                if *a == 0 { at == *b } else { (at - b) % a == 0 && (at - b) / a >= 0 }
            }
            Part::Empty => node.children.is_empty(),
            Part::Root => node.parent == Some(0),
        }
    }
}

impl Selector {
    pub fn new(source: &str) -> Result<Self> {
        let mut p = Parser { chars: source.trim().chars().collect(), at: 0 };
        let list = p.list().with_context(|| format!("Unsupported selector: {source}"))?;
        ensure!(p.at == p.chars.len(), "Unsupported selector: {source}");
        Ok(Self(list))
    }
}
struct Parser {
    chars: Vec<char>,
    at: usize,
}
impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.at += hit as usize;
        hit
    }
    fn space(&mut self) -> bool {
        let from = self.at;
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
        self.at > from
    }
    fn word(&mut self) -> Result<String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.at += 1;
                out.push(self.peek().context("Unfinished escape")?);
            } else if c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii() {
                out.push(c);
            } else {
                break;
            }
            self.at += 1;
        }
        ensure!(!out.is_empty(), "Expected a name");
        Ok(out)
    }
    fn quoted(&mut self) -> Result<Option<String>> {
        let Some(end @ ('"' | '\'')) = self.peek() else { return Ok(None) };
        self.at += 1;
        let mut out = String::new();
        loop {
            let c = self.peek().context("Unfinished text")?;
            self.at += 1;
            match c {
                '\\' => {
                    out.push(self.peek().context("Unfinished text")?);
                    self.at += 1;
                }
                c if c == end => return Ok(Some(out)),
                c => out.push(c),
            }
        }
    }
    fn list(&mut self) -> Result<List> {
        let mut out = vec![];
        loop {
            out.push(self.complex()?);
            self.space();
            if !self.eat(',') {
                return Ok(out);
            }
        }
    }
    fn complex(&mut self) -> Result<Complex> {
        let mut parts = vec![];
        loop {
            let gap = self.space();
            let link = match self.peek() {
                Some(c @ ('>' | '+' | '~')) => {
                    self.at += 1;
                    self.space();
                    c
                }
                None | Some(',' | ')') => break,
                _ => {
                    ensure!(gap || parts.is_empty(), "Unexpected character");
                    ' '
                }
            };
            parts.push((link, self.compound()?));
        }
        ensure!(!parts.is_empty(), "Empty selector");
        Ok(Complex(parts))
    }
    fn compound(&mut self) -> Result<Vec<Part>> {
        let mut out = vec![];
        while let Some(c) = self.peek() {
            match c {
                '*' => {
                    self.at += 1;
                    out.push(Part::Any);
                }
                '#' => {
                    self.at += 1;
                    out.push(Part::Attr("id".into(), '=', self.word()?, false));
                }
                '.' => {
                    self.at += 1;
                    out.push(Part::Attr("class".into(), '~', self.word()?, false));
                }
                '[' => out.push(self.attribute()?),
                ':' => out.push(self.pseudo()?),
                // A namespace prefix. Names are compared without it.
                '|' => {
                    self.at += 1;
                    out.clear();
                }
                c if c.is_alphanumeric() || matches!(c, '_' | '-' | '\\') || !c.is_ascii() => {
                    let word = self.word()?;
                    out.push(Part::Tag(word.rsplit(':').next().unwrap_or_default().to_owned()));
                }
                _ => break,
            }
        }
        ensure!(!out.is_empty(), "Empty selector");
        Ok(out)
    }
    fn attribute(&mut self) -> Result<Part> {
        self.at += 1;
        self.space();
        let name = self.word()?;
        self.space();
        if self.eat(']') {
            return Ok(Part::Attr(name, ' ', String::new(), false));
        }
        let op = self.peek().context("Unfinished attribute")?;
        self.at += 1;
        if op != '=' {
            ensure!("!~|^$*".contains(op) && self.eat('='), "Unknown comparison");
        }
        self.space();
        let value = match self.quoted()? {
            Some(v) => v,
            None => {
                let from = self.at;
                while self.peek().is_some_and(|c| c != ']' && !c.is_whitespace()) {
                    self.at += 1;
                }
                self.chars[from..self.at].iter().collect()
            }
        };
        self.space();
        let fold = self.eat('i') || self.eat('I');
        self.space();
        ensure!(self.eat(']'), "Unfinished attribute");
        Ok(Part::Attr(name, op, value, fold))
    }
    fn pseudo(&mut self) -> Result<Part> {
        self.at += 1;
        if self.eat(':') {
            self.word()?;
            return Ok(Part::Never);
        }
        let name = self.word()?.to_ascii_lowercase();
        if !self.eat('(') {
            return Ok(match name.as_str() {
                "first-child" => Part::Nth(0, 1, false, false),
                "last-child" => Part::Nth(0, 1, true, false),
                "first-of-type" => Part::Nth(0, 1, false, true),
                "last-of-type" => Part::Nth(0, 1, true, true),
                "only-child" => only(false),
                "only-of-type" => only(true),
                "empty" => Part::Empty,
                "root" => Part::Root,
                "checked" => attribute("checked"),
                "disabled" => attribute("disabled"),
                _ => bail!("Unknown pseudo-class"),
            });
        }
        let part = match name.as_str() {
            "not" => Part::Not(self.list()?),
            "is" | "matches" | "where" | "any" => Part::Is(self.list()?),
            "has" => Part::Has(self.list()?),
            "contains" => {
                self.space();
                Part::Contains(match self.quoted()? {
                    Some(v) => v,
                    None => {
                        let from = self.at;
                        let mut depth = 0;
                        while let Some(c) = self.peek() {
                            match c {
                                '(' => depth += 1,
                                ')' if depth == 0 => break,
                                ')' => depth -= 1,
                                _ => (),
                            }
                            self.at += 1;
                        }
                        self.chars[from..self.at].iter().collect::<String>().trim().to_owned()
                    }
                })
            }
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let from = self.at;
                while self.peek().is_some_and(|c| c != ')') {
                    self.at += 1;
                }
                let step = self.chars[from..self.at].iter().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
                let (a, b) = match step.as_str() {
                    "odd" => (2, 1),
                    "even" => (2, 0),
                    s => match s.split_once('n') {
                        Some((a, b)) => (
                            match a {
                                "" | "+" => 1,
                                "-" => -1,
                                a => a.trim_start_matches('+').parse()?,
                            },
                            if b.is_empty() { 0 } else { b.trim_start_matches('+').parse()? },
                        ),
                        None => (0, s.trim_start_matches('+').parse()?),
                    },
                };
                Part::Nth(a, b, name.contains("last"), name.ends_with("of-type"))
            }
            _ => bail!("Unknown pseudo-class"),
        };
        self.space();
        ensure!(self.eat(')'), "Missing bracket");
        Ok(part)
    }
}
fn attribute(name: &str) -> Part {
    Part::Attr(name.into(), ' ', String::new(), false)
}
fn only(same: bool) -> Part {
    let one = |last| Part::Not(vec![Complex(vec![(' ', vec![Part::Nth(0, 1, last, same)])])]);
    Part::Not(vec![Complex(vec![(' ', vec![one(false)])]), Complex(vec![(' ', vec![one(true)])])])
}
