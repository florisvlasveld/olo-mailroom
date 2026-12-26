//! The text of a mail being written: its document, and the same as HTML and
//! as plain text for whoever gets it.

pub mod doc;
pub mod html;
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
