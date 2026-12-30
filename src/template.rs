//! The part of Go's template language that tracker definitions use.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Var {
    Nil,
    Text(String),
    List(Vec<String>),
}
impl Var {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }
    fn truthy(&self) -> bool {
        match self {
            Self::Nil => false,
            Self::Text(s) => !s.is_empty(),
            Self::List(v) => !v.is_empty(),
        }
    }
    fn show(&self) -> String {
        match self {
            Self::Nil => String::new(),
            Self::Text(s) => s.clone(),
            Self::List(v) => v.join(","),
        }
    }
}
pub type Vars = HashMap<String, Var>;
/// How inserted values are escaped. Text written in the template itself stays as it is.
pub type Escape<'a> = &'a dyn Fn(&str) -> String;

enum Node {
    Text(String),
    Show(Vec<Token>),
    If(Vec<(Vec<Token>, Vec<Node>)>, Vec<Node>),
    Range(Vec<String>, Vec<Token>, Vec<Node>, Vec<Node>),
}
#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Pipe,
    Text(String),
    Name(String),
}
pub fn render(source: &str, vars: &Vars) -> Result<String> {
    render_with(source, vars, &str::to_owned)
}
pub fn render_with(source: &str, vars: &Vars, escape: Escape) -> Result<String> {
    if !source.contains("{{") {
        return Ok(source.to_owned());
    }
    let mut parts = pieces(source)?.into_iter().peekable();
    let (nodes, end) = block(&mut parts)?;
    ensure!(end.is_none(), "Unexpected end in template: {source}");
    let mut out = String::new();
    show(&nodes, &mut vars.clone(), escape, &mut out)?;
    Ok(out)
}
enum Piece {
    Text(String),
    Action(String),
}
fn pieces(source: &str) -> Result<Vec<Piece>> {
    let mut out = vec![];
    let mut rest = source;
    let mut trim = false;
    while let Some(at) = rest.find("{{") {
        let mut before = &rest[..at];
        if trim {
            before = before.trim_start();
        }
        let after = &rest[at + 2..];
        let end = after.find("}}").context("Unfinished template")?;
        let mut action = &after[..end];
        if action.starts_with("- ") {
            action = &action[1..];
            before = before.trim_end();
        }
        trim = action.ends_with(" -");
        out.push(Piece::Text(before.to_owned()));
        out.push(Piece::Action(action.strip_suffix('-').filter(|_| trim).unwrap_or(action).trim().to_owned()));
        rest = &after[end + 2..];
    }
    out.push(Piece::Text(if trim { rest.trim_start() } else { rest }.to_owned()));
    Ok(out)
}
type Pieces = std::iter::Peekable<std::vec::IntoIter<Piece>>;
/// Reads up to the matching `else` or `end`, which it returns.
fn block(parts: &mut Pieces) -> Result<(Vec<Node>, Option<String>)> {
    let mut out = vec![];
    while let Some(part) = parts.next() {
        let action = match part {
            Piece::Text(t) => {
                out.push(Node::Text(t));
                continue;
            }
            Piece::Action(a) => a,
        };
        let (word, rest) = action.split_once(char::is_whitespace).unwrap_or((&action, ""));
        match word {
            "end" | "else" => return Ok((out, Some(action))),
            "if" => {
                let mut tests = vec![];
                let mut test = tokens(rest)?;
                let other = loop {
                    let (body, end) = block(parts)?;
                    tests.push((test, body));
                    let end = end.context("Missing end in template")?;
                    if end == "end" {
                        break vec![];
                    }
                    if let Some(next) = end.trim_start_matches("else").trim().strip_prefix("if ") {
                        test = tokens(next)?;
                        continue;
                    }
                    let (body, end) = block(parts)?;
                    ensure!(end.as_deref() == Some("end"), "Missing end in template");
                    break body;
                };
                out.push(Node::If(tests, other));
            }
            "range" => {
                let (names, list) = match rest.split_once(":=") {
                    Some((n, l)) => (n.split(',').map(|s| s.trim().to_owned()).collect(), l),
                    None => (vec![], rest),
                };
                let (body, end) = block(parts)?;
                let mut other = vec![];
                if end.as_deref() == Some("else") {
                    other = block(parts)?.0;
                }
                out.push(Node::Range(names, tokens(list)?, body, other));
            }
            _ if word.starts_with("/*") || word.is_empty() => (),
            _ => out.push(Node::Show(tokens(&action)?)),
        }
    }
    Ok((out, None))
}
fn tokens(source: &str) -> Result<Vec<Token>> {
    let mut out = vec![];
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => (),
            '(' => out.push(Token::Open),
            ')' => out.push(Token::Close),
            '|' => out.push(Token::Pipe),
            '"' | '`' => {
                let mut text = String::new();
                loop {
                    match chars.next().context("Unfinished text in template")? {
                        '\\' if c == '"' => match chars.next().context("Unfinished text in template")? {
                            'n' => text.push('\n'),
                            't' => text.push('\t'),
                            q @ ('"' | '\\') => text.push(q),
                            other => text.extend(['\\', other]),
                        },
                        end if end == c => break,
                        other => text.push(other),
                    }
                }
                out.push(Token::Text(text));
            }
            c => {
                let mut name = String::from(c);
                while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '|' | '"')) {
                    name.push(c);
                }
                out.push(Token::Name(name));
            }
        }
    }
    Ok(out)
}
fn show(nodes: &[Node], vars: &mut Vars, escape: Escape, out: &mut String) -> Result<()> {
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Show(t) => out.push_str(&escape(&eval(t, vars)?.show())),
            Node::If(tests, other) => {
                let mut chosen = other;
                for (test, body) in tests {
                    if eval(test, vars)?.truthy() {
                        chosen = body;
                        break;
                    }
                }
                show(chosen, vars, escape, out)?;
            }
            Node::Range(names, list, body, other) => {
                let items = match eval(list, vars)? {
                    Var::List(v) => v,
                    Var::Text(s) if !s.is_empty() => vec![s],
                    _ => vec![],
                };
                if items.is_empty() {
                    show(other, vars, escape, out)?;
                }
                for (n, item) in items.into_iter().enumerate() {
                    if let [index, _] = names.as_slice() {
                        vars.insert(index.clone(), Var::text(n.to_string()));
                    }
                    if let Some(name) = names.last() {
                        vars.insert(name.clone(), Var::text(&*item));
                    }
                    let outer = vars.insert(".".into(), Var::Text(item));
                    show(body, vars, escape, out)?;
                    match outer {
                        Some(v) => vars.insert(".".into(), v),
                        None => vars.remove("."),
                    };
                }
            }
        }
    }
    Ok(())
}
fn eval(tokens: &[Token], vars: &Vars) -> Result<Var> {
    let mut at = 0;
    let mut piped = None;
    loop {
        let mut args = vec![];
        let mut name = None;
        while at < tokens.len() && tokens[at] != Token::Pipe {
            match &tokens[at] {
                Token::Open => {
                    let from = at + 1;
                    let mut depth = 1;
                    while depth > 0 {
                        at += 1;
                        match tokens.get(at).context("Missing bracket in template")? {
                            Token::Open => depth += 1,
                            Token::Close => depth -= 1,
                            _ => (),
                        }
                    }
                    args.push(eval(&tokens[from..at], vars)?);
                }
                Token::Text(t) => args.push(Var::text(&**t)),
                Token::Name(n) if n.starts_with(['.', '$']) => args.push(vars.get(n).cloned().unwrap_or(Var::Nil)),
                Token::Name(n) if n.starts_with(|c: char| c.is_ascii_digit() || c == '-') => args.push(Var::text(&**n)),
                Token::Name(n) => match n.as_str() {
                    "true" => args.push(Var::text("True")),
                    "false" | "nil" => args.push(Var::Nil),
                    _ if name.is_none() => name = Some(n.clone()),
                    _ => bail!("Unexpected {n} in template"),
                },
                _ => bail!("Unexpected bracket in template"),
            }
            at += 1;
        }
        args.extend(piped.take());
        let value = match &name {
            Some(name) => call(name, &args)?,
            None => args.into_iter().next().unwrap_or(Var::Nil),
        };
        if at >= tokens.len() {
            return Ok(value);
        }
        piped = Some(value);
        at += 1;
    }
}
fn call(name: &str, args: &[Var]) -> Result<Var> {
    let yes = |b| if b { Var::text("True") } else { Var::Nil };
    let arg = |n: usize| args.get(n).with_context(|| format!("Template function {name} needs more values"));
    Ok(match name {
        "and" => args.iter().find(|v| !v.truthy()).or(args.last()).cloned().unwrap_or(Var::Nil),
        "or" => args.iter().find(|v| v.truthy()).or(args.last()).cloned().unwrap_or(Var::Nil),
        "not" => yes(!arg(0)?.truthy()),
        "eq" => {
            let first = arg(0)?.show();
            yes(args[1..].iter().any(|v| v.show() == first))
        }
        "ne" => yes(arg(0)?.show() != arg(1)?.show()),
        "lt" | "le" | "gt" | "ge" => {
            let n = |v: &Var| v.show().parse::<f64>().unwrap_or(0.);
            let (a, b) = (n(arg(0)?), n(arg(1)?));
            yes(match name {
                "lt" => a < b,
                "le" => a <= b,
                "gt" => a > b,
                _ => a >= b,
            })
        }
        "join" => match arg(0)? {
            Var::List(v) => Var::text(v.join(&arg(1)?.show())),
            other => other.clone(),
        },
        "re_replace" => Var::text(replace(&arg(0)?.show(), &arg(1)?.show(), &arg(2)?.show())?),
        "len" => Var::text(match arg(0)? {
            Var::List(v) => v.len().to_string(),
            v => v.show().chars().count().to_string(),
        }),
        "print" => Var::text(args.iter().map(Var::show).collect::<String>()),
        _ => bail!("Unknown template function {name}"),
    })
}
/// Unicode blocks, which .NET calls `Is` and the name, with their first and last character.
const BLOCKS: &[(&str, &str, &str)] = &[
    ("BasicLatin", "0000", "007F"), ("Latin-1Supplement", "0080", "00FF"), ("LatinExtended-A", "0100", "017F"),
    ("LatinExtended-B", "0180", "024F"), ("IPAExtensions", "0250", "02AF"), ("SpacingModifierLetters", "02B0", "02FF"),
    ("CombiningDiacriticalMarks", "0300", "036F"), ("Greek", "0370", "03FF"), ("GreekandCoptic", "0370", "03FF"),
    ("Cyrillic", "0400", "04FF"), ("CyrillicSupplement", "0500", "052F"), ("Armenian", "0530", "058F"),
    ("Hebrew", "0590", "05FF"), ("Arabic", "0600", "06FF"), ("Syriac", "0700", "074F"), ("Thaana", "0780", "07BF"),
    ("Devanagari", "0900", "097F"), ("Bengali", "0980", "09FF"), ("Gurmukhi", "0A00", "0A7F"), ("Gujarati", "0A80", "0AFF"),
    ("Oriya", "0B00", "0B7F"), ("Tamil", "0B80", "0BFF"), ("Telugu", "0C00", "0C7F"), ("Kannada", "0C80", "0CFF"),
    ("Malayalam", "0D00", "0D7F"), ("Sinhala", "0D80", "0DFF"), ("Thai", "0E00", "0E7F"), ("Lao", "0E80", "0EFF"),
    ("Tibetan", "0F00", "0FFF"), ("Myanmar", "1000", "109F"), ("Georgian", "10A0", "10FF"), ("HangulJamo", "1100", "11FF"),
    ("Ethiopic", "1200", "137F"), ("Cherokee", "13A0", "13FF"), ("UnifiedCanadianAboriginalSyllabics", "1400", "167F"),
    ("Ogham", "1680", "169F"), ("Runic", "16A0", "16FF"), ("Tagalog", "1700", "171F"), ("Hanunoo", "1720", "173F"),
    ("Buhid", "1740", "175F"), ("Tagbanwa", "1760", "177F"), ("Khmer", "1780", "17FF"), ("Mongolian", "1800", "18AF"),
    ("Limbu", "1900", "194F"), ("TaiLe", "1950", "197F"), ("KhmerSymbols", "19E0", "19FF"),
    ("PhoneticExtensions", "1D00", "1D7F"), ("LatinExtendedAdditional", "1E00", "1EFF"), ("GreekExtended", "1F00", "1FFF"),
    ("GeneralPunctuation", "2000", "206F"), ("SuperscriptsandSubscripts", "2070", "209F"),
    ("CurrencySymbols", "20A0", "20CF"), ("CombiningDiacriticalMarksforSymbols", "20D0", "20FF"),
    ("CombiningMarksforSymbols", "20D0", "20FF"), ("LetterlikeSymbols", "2100", "214F"), ("NumberForms", "2150", "218F"),
    ("Arrows", "2190", "21FF"), ("MathematicalOperators", "2200", "22FF"), ("MiscellaneousTechnical", "2300", "23FF"),
    ("ControlPictures", "2400", "243F"), ("OpticalCharacterRecognition", "2440", "245F"),
    ("EnclosedAlphanumerics", "2460", "24FF"), ("BoxDrawing", "2500", "257F"), ("BlockElements", "2580", "259F"),
    ("GeometricShapes", "25A0", "25FF"), ("MiscellaneousSymbols", "2600", "26FF"), ("Dingbats", "2700", "27BF"),
    ("MiscellaneousMathematicalSymbols-A", "27C0", "27EF"), ("SupplementalArrows-A", "27F0", "27FF"),
    ("BraillePatterns", "2800", "28FF"), ("SupplementalArrows-B", "2900", "297F"),
    ("MiscellaneousMathematicalSymbols-B", "2980", "29FF"), ("SupplementalMathematicalOperators", "2A00", "2AFF"),
    ("MiscellaneousSymbolsandArrows", "2B00", "2BFF"), ("CJKRadicalsSupplement", "2E80", "2EFF"),
    ("KangxiRadicals", "2F00", "2FDF"), ("IdeographicDescriptionCharacters", "2FF0", "2FFF"),
    ("CJKSymbolsandPunctuation", "3000", "303F"), ("Hiragana", "3040", "309F"), ("Katakana", "30A0", "30FF"),
    ("Bopomofo", "3100", "312F"), ("HangulCompatibilityJamo", "3130", "318F"), ("Kanbun", "3190", "319F"),
    ("BopomofoExtended", "31A0", "31BF"), ("KatakanaPhoneticExtensions", "31F0", "31FF"),
    ("EnclosedCJKLettersandMonths", "3200", "32FF"), ("CJKCompatibility", "3300", "33FF"),
    ("CJKUnifiedIdeographsExtensionA", "3400", "4DBF"), ("YijingHexagramSymbols", "4DC0", "4DFF"),
    ("CJKUnifiedIdeographs", "4E00", "9FFF"), ("YiSyllables", "A000", "A48F"), ("YiRadicals", "A490", "A4CF"),
    ("HangulSyllables", "AC00", "D7AF"), ("PrivateUse", "E000", "F8FF"), ("PrivateUseArea", "E000", "F8FF"),
    ("CJKCompatibilityIdeographs", "F900", "FAFF"), ("AlphabeticPresentationForms", "FB00", "FB4F"),
    ("ArabicPresentationForms-A", "FB50", "FDFF"), ("VariationSelectors", "FE00", "FE0F"),
    ("CombiningHalfMarks", "FE20", "FE2F"), ("CJKCompatibilityForms", "FE30", "FE4F"), ("SmallFormVariants", "FE50", "FE6F"),
    ("ArabicPresentationForms-B", "FE70", "FEFF"), ("HalfwidthandFullwidthForms", "FF00", "FFEF"),
    ("Specials", "FFF0", "FFFF"),
];
/// Writes blocks such as `\p{IsCyrillic}` as ranges, because only .NET knows them by name.
fn ranges(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let block = ["\\p{Is", "\\P{Is"].iter().find_map(|start| rest.strip_prefix(start)).and_then(|r| r.split_once('}'));
        if let Some((name, after)) = block
            && let Some((_, first, last)) = BLOCKS.iter().find(|b| b.0 == name)
        {
            let not = if rest.starts_with("\\P") { "^" } else { "" };
            out += &format!("[{not}\\x{{{first}}}-\\x{{{last}}}]");
            rest = after;
        } else {
            // The character after a backslash belongs to it, so that `\\p` stays as it is.
            let end = rest.char_indices().nth(2).map_or(rest.len(), |c| c.0);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
    }
    out + rest
}
/// Definitions write patterns for .NET, so lookaround and `$1` directly before a letter must work.
pub fn pattern(source: &str) -> Result<fancy_regex::Regex> {
    fancy_regex::RegexBuilder::new(&ranges(source))
        .backtrack_limit(500_000)
        .build()
        .with_context(|| format!("Unsupported pattern: {source}"))
}
pub fn replace(text: &str, find: &str, with: &str) -> Result<String> {
    let find = pattern(find)?;
    let mut out = String::new();
    let mut last = 0;
    for c in find.captures_iter(text) {
        let c = c?;
        let hit = c.get(0).context("Missing match")?;
        out.push_str(&text[last..hit.start()]);
        last = hit.end();
        let mut rest = with;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            if let Some(next) = rest.strip_prefix('$') {
                out.push('$');
                rest = next;
            } else if let Some((name, next)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
                let group = name.parse::<usize>().map_or_else(|_| c.name(name), |n| c.get(n));
                out.push_str(group.map_or("", |m| m.as_str()));
                rest = next;
            } else {
                let n = rest.bytes().take_while(u8::is_ascii_digit).count();
                if n == 0 {
                    out.push('$');
                } else {
                    out.push_str(rest[..n].parse::<usize>().ok().and_then(|n| c.get(n)).map_or("", |m| m.as_str()));
                    rest = &rest[n..];
                }
            }
        }
        out.push_str(rest);
    }
    out.push_str(&text[last..]);
    Ok(out)
}
