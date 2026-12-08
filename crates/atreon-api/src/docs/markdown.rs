//! Markdown from plans, handoffs and findings, rendered so nothing an
//! agent wrote can run or load anything in the reader's browser.
//!
//! - Raw HTML is shown as text.
//! - Links keep only `http(s)`, `mailto`, in-page (`#`) and site-relative
//!   (`/`) targets; others become plain text.
//! - Images never load: they become links to the image.
//! - Headings are moved down two levels, under the page's own headings.

use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

fn allowed(url: &str) -> bool {
    atreon_findings::safe_url(url)
        || (url.starts_with('#') && !url.contains(['"', '<', '>']))
        || (url.starts_with('/') && !url.starts_with("//"))
}

fn demote(level: HeadingLevel) -> HeadingLevel {
    match level {
        HeadingLevel::H1 => HeadingLevel::H3,
        HeadingLevel::H2 => HeadingLevel::H4,
        HeadingLevel::H3 => HeadingLevel::H5,
        _ => HeadingLevel::H6,
    }
}

/// `text` as HTML.
pub(crate) fn render(text: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    // Whether each open link or image was kept, innermost last.
    let mut kept: Vec<bool> = Vec::new();
    let events = Parser::new_ext(text, options).filter_map(|event| match event {
        Event::Html(s) | Event::InlineHtml(s) => Some(Event::Text(s)),
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let ok = allowed(&dest_url);
            kept.push(ok);
            ok.then_some(Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }))
        }
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let ok = allowed(&dest_url);
            kept.push(ok);
            ok.then_some(Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }))
        }
        Event::End(TagEnd::Link | TagEnd::Image) => kept
            .pop()
            .unwrap_or(false)
            .then_some(Event::End(TagEnd::Link)),
        Event::Start(Tag::Heading {
            level,
            id,
            classes,
            attrs,
        }) => Some(Event::Start(Tag::Heading {
            level: demote(level),
            id,
            classes,
            attrs,
        })),
        Event::End(TagEnd::Heading(level)) => Some(Event::End(TagEnd::Heading(demote(level)))),
        Event::Start(Tag::FootnoteDefinition(_)) | Event::End(TagEnd::FootnoteDefinition) => None,
        other => Some(other),
    });
    let mut out = String::with_capacity(text.len() * 3 / 2);
    // Tables scroll inside their own box on narrow screens.
    let events = events.flat_map(|e| match e {
        Event::Start(Tag::Table(a)) => vec![
            Event::Html(CowStr::Borrowed("<div class=\"table\">")),
            Event::Start(Tag::Table(a)),
        ],
        Event::End(TagEnd::Table) => vec![
            Event::End(TagEnd::Table),
            Event::Html(CowStr::Borrowed("</div>")),
        ],
        other => vec![other],
    });
    html::push_html(&mut out, events);
    out
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn raw_html_and_unsafe_links_never_reach_the_page() {
        let out = render("<script>alert(1)</script>\n\nhi <b onclick=x>b</b>");
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("<b "), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");

        let out = render("[x](javascript:alert(1)) and [y](https://example.com/a?b=\"c\")");
        assert!(!out.contains("javascript:"), "{out}");
        assert!(out.contains("x and"), "{out}");
        assert!(
            out.contains("href=\"https://example.com/a?b=%22c%22\""),
            "{out}"
        );

        let out = render("![pixel](https://tracker.example/p.png)");
        assert!(!out.contains("<img"), "{out}");
        assert!(
            out.contains("<a href=\"https://tracker.example/p.png\">pixel</a>"),
            "{out}"
        );

        let out = render("# Top\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done");
        assert!(out.contains("<h3>Top</h3>"), "{out}");
        assert!(out.contains("<div class=\"table\"><table>"), "{out}");
        assert!(out.contains("checkbox"), "{out}");
    }
}
