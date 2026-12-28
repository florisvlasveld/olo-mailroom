//! What an IMAP server says, taken apart (RFC 9051, 9): words, texts in
//! quotes or counted, and lists of those.

/// One thing in a line.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Word(String),
    Text(Vec<u8>),
    List(Vec<Item>),
    Nil,
}

impl Item {
    /// A word, or a text that can be read as one.
    pub fn word(&self) -> Option<&str> {
        match self {
            Item::Word(w) => Some(w),
            Item::Text(t) => std::str::from_utf8(t).ok(),
            _ => None,
        }
    }

    pub fn is(&self, word: &str) -> bool {
        matches!(self, Item::Word(w) if w.eq_ignore_ascii_case(word))
    }

    pub fn list(&self) -> &[Item] {
        if let Item::List(l) = self { l } else { &[] }
    }

    pub fn number<T: std::str::FromStr>(&self) -> Option<T> {
        self.word()?.parse().ok()
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Item::Text(t) => Some(t),
            Item::Word(w) => Some(w.as_bytes()),
            _ => None,
        }
    }
}

/// How a server ends a command, or greets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Ok,
    No,
    Bad,
    /// It hangs up.
    Bye,
    /// Signed in by the connection itself.
    Already,
}

/// A line of the server's, with the texts that belong in it.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// How something went. `tag`: what it is the answer to. `code`: what
    /// stood in brackets.
    Status { tag: Option<String>, how: How, code: Vec<Item>, words: String },
    /// `* 12 FETCH (…)`, without the star.
    Data(Vec<Item>),
    /// It waits for the rest of a command.
    Go,
}

/// A line as it was read: what was counted stands apart.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Line(Vec<u8>),
    Counted(Vec<u8>),
}

/// How deep lists may stand in each other: a server that goes on for ever
/// doesn't take the program along.
const DEEPEST: usize = 100;

/// The bytes that a line says will follow it.
pub fn counted(line: &[u8]) -> Option<usize> {
    let inner = line.strip_suffix(b"}")?;
    let at = inner.iter().rposition(|b| *b == b'{')?;
    std::str::from_utf8(&inner[at + 1..]).ok()?.trim_end_matches('+').parse().ok()
}

/// A line without that count.
pub fn uncounted(line: &[u8]) -> &[u8] {
    let line = line.iter().rposition(|b| *b == b'{').map_or(line, |at| &line[..at]);
    line.strip_suffix(b"~").unwrap_or(line)
}

impl Said {
    pub fn read(pieces: Vec<Piece>) -> Option<Said> {
        let Some(Piece::Line(first)) = pieces.first() else { return None };
        if first.first() == Some(&b'+') {
            return Some(Said::Go);
        }
        let space = first.iter().position(|b| *b == b' ')?;
        let tag = std::str::from_utf8(&first[..space]).ok()?;
        let tag = (tag != "*").then(|| tag.to_owned());
        let rest = &first[space + 1..];
        let end = rest.iter().position(|b| *b == b' ').unwrap_or(rest.len());
        let how = match rest[..end].to_ascii_uppercase().as_slice() {
            b"OK" => Some(How::Ok),
            b"NO" => Some(How::No),
            b"BAD" => Some(How::Bad),
            b"BYE" => Some(How::Bye),
            b"PREAUTH" => Some(How::Already),
            _ => None,
        };
        if let Some(how) = how {
            // (Its words can be anything, brackets that never close too.)
            let words = String::from_utf8_lossy(rest.get(end + 1..).unwrap_or(b"")).into_owned();
            let (code, words) = match words.strip_prefix('[').and_then(|w| w.split_once(']')) {
                Some((c, w)) => (items(&[Piece::Line(c.as_bytes().to_vec())]).unwrap_or_default(), w.trim_start().to_owned()),
                None => (Vec::new(), words),
            };
            return Some(Said::Status { tag, how, code, words });
        }
        if tag.is_some() {
            return None;
        }
        let mut pieces = pieces;
        if let Some(Piece::Line(l)) = pieces.first_mut() {
            l.drain(..=space);
        }
        Some(Said::Data(items(&pieces)?))
    }
}

/// None: brackets that don't fit, or too deep.
pub fn items(pieces: &[Piece]) -> Option<Vec<Item>> {
    let mut open: Vec<Vec<Item>> = vec![Vec::new()];
    for p in pieces {
        let l = match p {
            Piece::Counted(b) => {
                open.last_mut()?.push(Item::Text(b.clone()));
                continue;
            }
            Piece::Line(l) => l,
        };
        let mut i = 0;
        while i < l.len() {
            match l[i] {
                b' ' => i += 1,
                b'(' => {
                    if open.len() > DEEPEST {
                        return None;
                    }
                    open.push(Vec::new());
                    i += 1;
                }
                b')' => {
                    let done = open.pop()?;
                    open.last_mut()?.push(Item::List(done));
                    i += 1;
                }
                b'"' => {
                    let mut text = Vec::new();
                    i += 1;
                    while *l.get(i)? != b'"' {
                        i += usize::from(l[i] == b'\\');
                        text.push(*l.get(i)?);
                        i += 1;
                    }
                    open.last_mut()?.push(Item::Text(text));
                    i += 1;
                }
                _ => {
                    let from = i;
                    while i < l.len() && !matches!(l[i], b' ' | b'(' | b')') {
                        // (`BODY[HEADER.FIELDS (DATE)]` is one word.)
                        let whole = l[i] == b'[' && (l[from..i].eq_ignore_ascii_case(b"BODY") || l[from..i].eq_ignore_ascii_case(b"BODY.PEEK"));
                        i = if whole { i + l[i..].iter().position(|b| *b == b']')? } else { i } + 1;
                    }
                    let word = String::from_utf8_lossy(&l[from..i]).into_owned();
                    open.last_mut()?.push(if word.eq_ignore_ascii_case("NIL") { Item::Nil } else { Item::Word(word) });
                }
            }
        }
    }
    if open.len() == 1 { open.pop() } else { None }
}

/// The numbers in `1:4,7`. None: that isn't one, or it names more than `most`.
pub fn numbers(set: &str, most: usize) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in set.split(',').filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once(':').unwrap_or((part, part));
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        let (a, b) = (a.min(b), a.max(b));
        if (b - a) as usize >= most.saturating_sub(out.len()) {
            return None;
        }
        out.extend(a..=b);
    }
    Some(out)
}

/// Whether a set such as `1:4,7` has this number in it, however many it has.
pub fn within(set: &str, n: u32) -> bool {
    set.split(',').any(|p| {
        let (a, b) = p.split_once(':').unwrap_or((p, p));
        matches!((a.parse::<u32>(), b.parse::<u32>()), (Ok(a), Ok(b)) if (a.min(b)..=a.max(b)).contains(&n))
    })
}

/// The shortest way to name these numbers.
pub fn set(numbers: &[u32]) -> String {
    let mut all = numbers.to_vec();
    all.sort_unstable();
    all.dedup();
    let mut out = String::new();
    let mut i = 0;
    while i < all.len() {
        let mut j = i;
        while j + 1 < all.len() && all[j + 1] == all[j] + 1 {
            j += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&if i == j { all[i].to_string() } else { format!("{}:{}", all[i], all[j]) });
        i = j + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(s: &str) -> Vec<Item> {
        match Said::read(vec![Piece::Line(s.as_bytes().to_vec())]) {
            Some(Said::Data(d)) => d,
            other => panic!("{other:?}"),
        }
    }
    fn w(s: &str) -> Item {
        Item::Word(s.into())
    }

    #[test]
    fn a_line_taken_apart() {
        assert_eq!(
            data(r"* 12 FETCH (UID 5 FLAGS (\Seen $Junk) X NIL)"),
            [w("12"), w("FETCH"), Item::List(vec![w("UID"), w("5"), w("FLAGS"), Item::List(vec![w(r"\Seen"), w("$Junk")]), w("X"), Item::Nil])]
        );
        assert_eq!(data(r#"* LIST (\HasNoChildren) "/" "a \"b\" \\c""#)[3], Item::Text(br#"a "b" \c"#.to_vec()));
        assert_eq!(data("* 1 FETCH (BODY[HEADER.FIELDS (DATE X)] \"\" BODY[1]<0> NIL)")[2].list()[0], w("BODY[HEADER.FIELDS (DATE X)]"));
        // A folder may have such brackets in its name.
        assert_eq!(data("* LIST () NIL [Old]/x[")[3], w("[Old]/x["));
        let said = Said::read(vec![Piece::Line(b"* 3 FETCH (BODY[] ".to_vec()), Piece::Counted(b"a)(\r\n".to_vec()), Piece::Line(b" UID 9)".to_vec())]).unwrap();
        assert_eq!(said, Said::Data(vec![w("3"), w("FETCH"), Item::List(vec![w("BODY[]"), Item::Text(b"a)(\r\n".to_vec()), w("UID"), w("9")])]));
        for bad in ["* 1 FETCH (UID", "* 1 FETCH )", "* LIST () \"/\" \"x", "* X (BODY[1", ""] {
            assert_eq!(Said::read(vec![Piece::Line(bad.as_bytes().to_vec())]), None, "{bad}");
        }
        assert_eq!(Said::read(vec![Piece::Line([b"* X ".to_vec(), vec![b'('; 5000]].concat())]), None);
    }

    #[test]
    fn how_it_went() {
        let read = |s: &str| Said::read(vec![Piece::Line(s.as_bytes().to_vec())]).unwrap();
        assert_eq!(read("a1 OK [COPYUID 7 1:2 3,5] Done"), Said::Status { tag: Some("a1".into()), how: How::Ok, code: vec![w("COPYUID"), w("7"), w("1:2"), w("3,5")], words: "Done".into() });
        assert_eq!(read("* bye"), Said::Status { tag: None, how: How::Bye, code: vec![], words: String::new() });
        assert_eq!(read("* NO [odd"), Said::Status { tag: None, how: How::No, code: vec![], words: "[odd".into() });
        assert_eq!((read("+ idling"), read("+")), (Said::Go, Said::Go));
    }

    #[test]
    fn numbers_there_and_back() {
        assert_eq!(set(&[7, 3, 4, 5, 5, 9]), "3:5,7,9");
        assert_eq!(numbers("3:5,7,9", 100), Some(vec![3, 4, 5, 7, 9]));
        assert_eq!(numbers("5:3", 100), Some(vec![3, 4, 5]));
        assert_eq!((numbers("1:4294967295", 1000), numbers("x", 9), numbers("1:3", 2)), (None, None, None));
        assert_eq!(numbers("1:3", 3).unwrap().len(), 3);
        assert_eq!([1, 3, 6, 7].map(|n| within("1:4294967295", n) as u8 + within("5:2,7", n) as u8), [1, 2, 1, 2]);
        assert_eq!((counted(b"* 1 FETCH (BODY[] {12}"), counted(b"x {3+}"), counted(b"x {a}"), counted(b"x")), (Some(12), Some(3), None, None));
        assert_eq!((uncounted(b"BODY[] {12}"), uncounted(b"BINARY[1] ~{12}")), (&b"BODY[] "[..], &b"BINARY[1] "[..]));
    }
}
