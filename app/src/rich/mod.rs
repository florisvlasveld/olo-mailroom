//! The text of a mail being written: its document, and the same as HTML and
//! as plain text for whoever gets it.

pub mod doc;
pub mod html;
pub mod markdown;
pub mod read;
pub mod table;

use olo_kit::{Font, FontStyle, FontWeight, style};

pub use doc::{Doc, Style};

/// The face a style is drawn in: Olo's own for text that names none.
pub fn font(s: &Style) -> Font {
    let weight = if s.bold { FontWeight::BOLD } else { FontWeight::NORMAL };
    let mut f = match s.family.as_str() {
        doc::MONOSPACE => style::mono_font(weight),
        "" => style::ui_font(weight),
        name => Font { family: name.to_owned().into(), ..style::ui_font(weight) },
    };
    if s.italic {
        f.style = FontStyle::Italic;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::{
        doc::{Align, List, MONOSPACE, Para, Picture, Row, Run},
        *,
    };

    fn keep(cid: &str) -> Option<(f32, f32)> {
        (cid == "one@x").then_some((100.0, 50.0))
    }

    fn back(html: &str) -> Doc {
        read::read(html, &keep)
    }

    /// A document of (text, style) and how each paragraph is set.
    fn doc(parts: &[(&str, Style)], paras: Vec<Para>) -> Doc {
        let text: String = parts.iter().map(|p| p.0).collect();
        Doc::with_paras(text, Some(parts.iter().map(|p| Run { len: p.0.len(), style: p.1.clone() }).collect()), Some(paras))
    }

    /// The font of an account is there before the first letter, and after the
    /// last one went. What has a font of its own keeps it.
    #[test]
    fn a_text_begins_in_the_font_it_was_given() {
        let look = doc::Look { family: "Verdana".into(), size: 14.0 };
        let is = |s: Style| s.family == look.family && s.size == look.size;
        let mut d = Doc::new(String::new(), None);
        d.dress(&look);
        assert!(is(d.style_at(0)));
        d.edit(0..0, "Hi", 0..0);
        assert!(is(d.style_at(2)));
        d.edit(0..2, "", 0..2);
        assert!(d.text().is_empty() && is(d.style_at(0)));
        let mut t = doc(&[("Hi [name],", Style::default()), (" soon", Style { family: "Georgia".into(), ..Style::default() })], vec![Para::default()]);
        t.dress(&look);
        assert!(is(t.style_at(3)) && t.style_at(12).family == "Georgia" && t.style_at(12).size == doc::DEFAULT_SIZE);
    }

    #[test]
    fn what_was_written_comes_back_the_same() {
        let plain = Style::default;
        let item = |list, level| Para { list, level, ..Para::default() };
        let row = |header| Para { row: Some(Row { columns: Vec::new(), header }), ..Para::default() };
        let parts = [
            ("Hi  Mona,\n\nB it ", plain()),
            ("is", Style { bold: true, italic: true, ..plain() }),
            (". See ", plain()),
            ("the page", Style { link: Some("https://harbour.example/?a=1&b=2".into()), ..plain() }),
            (" <now>\none\n", plain()),
            ("deeper\n", Style { color: Some([200, 0, 0]), size: 24.0, ..plain() }),
            ("first\nsecond\nquoted\ntwice\n", plain()),
            ("let x;\n", Style { family: MONOSPACE.into(), ..plain() }),
            ("in the middle\na\tb\n1\t\n", plain()),
            ("\u{fffc}", Style { picture: Some(Picture { cid: "one@x".into(), width: 80.0, height: 40.0, alt: "Cover".into() }), ..plain() }),
            (" end", plain()),
        ];
        let paras = vec![
            Para::default(),
            Para::default(),
            Para::default(),
            item(List::Bullet, 0),
            item(List::Number, 1),
            item(List::Bullet, 0),
            item(List::Number, 0),
            Para { quote: 1, ..Para::default() },
            Para { quote: 2, ..Para::default() },
            Para::default(),
            Para { align: Align::Center, ..Para::default() },
            row(true),
            row(false),
            Para::default(),
        ];
        let d = doc(&parts, paras);
        let there = html::html(&d);
        let b = back(&there);
        assert_eq!(b.text(), d.text(), "{there}");
        assert_eq!(b.paras(), d.paras(), "{there}");
        assert_eq!(b.runs(), d.runs(), "{there}");
        // And as Mailroom keeps it.
        let k = Doc::read(&d.keep());
        assert_eq!((k.text(), k.paras(), k.runs()), (d.text(), d.paras(), d.runs()));
        assert_eq!(
            html::plain(&d),
            "Hi  Mona,\n\nB it is. See the page <https://harbour.example/?a=1&b=2> <now>\n- one\n  1. deeper\n- first\n1. second\n> quoted\n>> twice\nlet x;\nin the middle\na | b\n1 |\n[Cover] end"
        );
    }

    #[test]
    fn as_markdown() {
        let md = |html: &str| markdown::markdown(&back(html), 0);
        assert_eq!(
            md(
                "<p>Hi Sam,<p>Here are <b>both </b>versions, <i>with</i> <a href=\"https://x.example/a_b?c=1\">the <b>new</b> title</a>:<ul><li><b>A</b> keeps the sail<li>B<ol><li>red<li>blue</ol><li>C</ul><p>Until <s>Friday</s> Thursday.<br>Mona"
            ),
            "Hi Sam,\n\nHere are **both** versions, *with* [the **new** title](https://x.example/a_b?c=1):\n\n- **A** keeps the sail\n- B\n    1. red\n    2. blue\n- C\n\nUntil ~~Friday~~ Thursday.  \nMona"
        );
        // Headings, code, and a table with a header and one without.
        assert_eq!(
            md(
                "<h1>Spring</h1><h2>Two <i>colours</i></h2><p>Run <code>make</code>:<pre>a\n\n  b</pre><table><tr><th>Who<th>What</tr><tr><td>Ivo<td>a|b</tr></table><p>x<table><tr><td>1<td>2</tr></table>"
            ),
            "# Spring\n\n## Two *colours*\n\nRun `make`:\n\n```\na\n\n  b\n```\n\n| Who | What |\n| --- | --- |\n| Ivo | a\\|b |\n\nx\n\n|  |  |\n| --- | --- |\n| 1 | 2 |"
        );
        // Quotations end where they end.
        assert_eq!(md("Yes.<blockquote>Shall we?<blockquote>When?</blockquote>At nine.</blockquote>Fine."), "Yes.\n\n> Shall we?\n>\n> > When?\n>\n> At nine.\n\nFine.");
        // Signs are signs, addresses are links, and a list that was typed is
        // a list.
        assert_eq!(
            markdown::markdown(&read::words("# 5 * 3 < 20 [x] snake_case _so_ C:\\new\n- one\n--\nEva\nhttps://club.example/a mail eva@club.example"), 0),
            "\\# 5 \\* 3 \\< 20 \\[x\\] snake_case \\_so\\_ C:\\\\new  \n- one  \n\\--  \nEva  \n<https://club.example/a> mail <eva@club.example>"
        );
        // Under a heading of the mail itself, and a page in one width.
        assert_eq!(markdown::markdown(&back("<h1>Spring</h1>"), 1), "## Spring");
        assert_eq!(md("<pre>one\ntwo</pre>"), "one  \ntwo");
        assert_eq!(md(""), "");
        // The mail before it, with the line above it, can stay behind.
        let own = |html: &str| markdown::without_quote(&back(html)).map(|d| markdown::markdown(&d, 0));
        assert_eq!(own("<p><b>Yes</b>.</p><p>On Monday Eva wrote:</p><blockquote>Shall we?<br>Eva</blockquote><br>").as_deref(), Some("**Yes**."));
        assert_eq!(own("Yes.<blockquote>Shall we?</blockquote>Fine."), None);
        assert_eq!(own("<blockquote>Shall we?</blockquote>"), None);
        // But not a mail that is passed on.
        assert_eq!(own("See below.<blockquote>Begin forwarded message:<br>From: Jo<br>Hello</blockquote>"), None);
        assert_eq!(own("See below.<br>---------- Doorgestuurd bericht ---------<blockquote>Hallo</blockquote>"), None);
    }

    #[test]
    fn drafts_of_other_programs() {
        // Gmail's page.
        let d = back(
            "<div dir=\"ltr\"><div>Hi Eva,</div><div><br></div><div>Saturday is <b>fine</b>.&nbsp; I&#39;ll drive.<br></div><ul><li>boat</li><li>oars &amp; vests<ul><li>four</li></ul></li></ul><div>See <a href=\"https://club.example\">the site</a></div></div>",
        );
        assert_eq!(d.text(), "Hi Eva,\n\nSaturday is fine.  I'll drive.\n\nboat\noars & vests\nfour\n\nSee the site");
        assert_eq!((d.paras()[4].list, d.paras()[6].level), (List::Bullet, 1));
        assert_eq!(d.link_at(d.text().len() - 1), Some("https://club.example"));
        // Word: its paragraphs have no room, and its empty ones hold a space.
        let d = back(
            "<html><head><style>p {margin:0}</style><title>x</title></head><body lang=EN-GB><div class=WordSection1><p class=MsoNormal><span style='font-size:11.0pt;font-family:\"Calibri\",sans-serif;color:#1F497D'>Hallo Zoë,<o:p></o:p></span></p><p class=MsoNormal><o:p>&nbsp;</o:p></p><p class=MsoNormal>Caf&eacute; at\r\n nine?</p></div></body></html>",
        );
        assert_eq!(d.text(), "Hallo Zoë,\n\nCafé at nine?");
        assert_eq!(d.runs()[0].style, Style { color: Some([0x1f, 0x49, 0x7d]), ..Style::default() });
        // Paragraphs with room around them, a layout made of tables, and
        // things that were left open.
        let d = back("<p>One<p>Two<table width=600><tr><td><p>Left<br>under<td><div>Right</table><script>no()</script><!-- no --><p style=\"margin:0\">Three</b> 1 < 2");
        assert_eq!(d.text(), "One\n\nTwo\n\nLeft\nunder\n\nRight\nThree 1 < 2");
        // Pictures that don't come along leave nothing behind.
        assert_eq!(back("a<img src=\"https://x.example/1.png\"><img src=\"cid:none\"> b<img src=\"cid:one@x\" width=50>").text(), "a b\u{fffc}");
        assert_eq!(back("").text(), "");
        assert_eq!(back("<div>").paras().len(), 1);
    }

    #[test]
    fn words_alone_become_quotations_and_links() {
        let d = read::words("Fine by me.\n> Shall we? https://club.example/a\n> > Yes");
        assert_eq!(d.text(), "Fine by me.\nShall we? https://club.example/a\nYes");
        assert_eq!(d.paras().iter().map(|p| p.quote).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(d.link_at(d.text().find("club").unwrap()), Some("https://club.example/a"));
        assert_eq!(d.undo_name(), None);
    }

    #[test]
    fn pasting_with_looks_is_one_step() {
        let mut d = Doc::new("Before after".into(), None);
        let bold = back("<b>one</b><ul><li>two</li></ul>three");
        // In the middle of a line only what begins there is set as it was.
        d.insert_doc(7..7, &bold, 7..7, "Paste");
        assert_eq!(d.text(), "Before one\n\ntwo\n\nthreeafter");
        assert_eq!(d.paras().iter().map(|p| p.list).collect::<Vec<_>>(), [List::None, List::None, List::Bullet, List::None, List::None]);
        assert!(d.style_at(9).bold && !d.style_at(3).bold && !d.style_at(d.text().len()).bold);
        assert_eq!(d.undo_name(), Some("Paste"));
        d.undo(0..0);
        assert_eq!((d.text(), d.paras().len(), d.runs().len()), ("Before after", 1, 1));
        // What is typed after a link is no part of it.
        let mut d = back("<a href=\"https://x.example\">here</a>");
        d.edit(4..4, "!", 4..4);
        assert_eq!((d.link_at(4), d.link_at(3)), (None, Some("https://x.example")));
        assert_eq!(d.link_around(2).map(|l| l.0), Some(0..4));
    }
}
