use crate::core::{AppError, Res};
use crate::editorial::escape;
use lol_html::{RewriteStrSettings, element, rewrite_str};

pub const LAYOUT: &str = "illustrated-v1";
const SHELL: &str = include_str!("illustrated.html");

// Only these tag/role pairs can acquire presentation. Authors supply content and
// roles. All CSS, including the dark palette, belongs to this versioned layout.
pub fn style(tag: &str, role: &str) -> Option<&'static str> {
    Some(match (tag, role) {
        ("table", "masthead") => "width:100%",
        ("td", "masthead-cell") => "padding:0 8px 13px 0;color:#19201d",
        ("a", "wordmark") => {
            "color:#19201d;text-decoration:none;font:38px/1 Georgia,'Times New Roman',serif;letter-spacing:-2px"
        }
        ("span", "brand-dot") => "color:#294bc4",
        ("td", "issue-number") => {
            "white-space:nowrap;color:#4d5757;font:bold 12px/1.3 'Courier New',Courier,monospace;letter-spacing:.5px;text-transform:uppercase"
        }
        ("table", "masthead-rule") => "width:100%;margin:0 0 20px",
        ("td", "rule-accent") => {
            "width:44px;height:3px;background:#294bc4;font-size:1px;line-height:1px"
        }
        ("td", "rule-line") => "border-bottom:1px solid #adb5b1;font-size:1px;line-height:1px",
        ("p", "edition-date") => {
            "margin:0 0 8px;font:12px/1.45 'Courier New',Courier,monospace;letter-spacing:.4px;text-transform:uppercase;color:#4d5757"
        }
        ("h1", "title") => {
            "margin:0 0 13px;font:normal 46px/1.025 Georgia,'Times New Roman',serif;letter-spacing:-1.55px;color:#19201d"
        }
        ("p", "deck") => "margin:0 0 12px;font:17px/1.48 Arial,Helvetica,sans-serif;color:#47544e",
        ("p", "coverage") => {
            "margin:0 0 21px;font:12px/1.4 Arial,Helvetica,sans-serif;color:#4d5757"
        }
        ("div", "section") => "border-top:1px solid #bac2bf;padding-top:17px;margin-top:22px",
        ("p", "section-label") => {
            "margin:0 0 9px;font:bold 12px/1.4 'Courier New',Courier,monospace;letter-spacing:.45px;text-transform:uppercase;color:#304ea7"
        }
        ("span", "section-date") => "font-weight:400;color:#4d5757",
        ("h2", "lead-title") => {
            "margin:0 0 10px;font:normal 33px/1.1 Georgia,'Times New Roman',serif;letter-spacing:-.65px;color:#19201d"
        }
        ("p", "body") => "margin:0 0 15px;font:16px/1.55 Arial,Helvetica,sans-serif;color:#27312e",
        ("p", "figure") => "margin:10px 0 18px;text-align:center",
        ("img", "engraving") => {
            "display:block;width:100%;max-width:568px;height:auto;margin:0 auto;border:0"
        }
        ("p", "sources") => {
            "margin:0 0 20px;font:14px/1.5 Arial,Helvetica,sans-serif;color:#40504e"
        }
        ("a", "source") => "color:#304ea7;text-decoration:underline;text-underline-offset:2px",
        ("h3", "brief-title") => {
            "margin:20px 0 6px;color:#19201d;font:bold 18px/1.25 Arial,Helvetica,sans-serif"
        }
        ("span", "brief-date") => "font:12px/1.4 'Courier New',Courier,monospace;color:#4d5757",
        _ => return None,
    })
}

pub fn render(body: &str, subject: &str, preheader: &str, footer: &str) -> Res<Option<String>> {
    if !body.contains(r#"data-newsman-layout="illustrated-v1""#) {
        return Ok(None);
    }
    let mut marked = false;
    let content = rewrite_str(
        body,
        RewriteStrSettings {
            element_content_handlers: vec![
                element!(r#"div[data-newsman-layout="illustrated-v1"]"#, |el| {
                    marked = true;
                    el.remove_attribute("data-newsman-layout");
                    Ok(())
                }),
                element!(
                    r#"div[data-newsman-layout="illustrated-v1"] [data-newsman-role]"#,
                    |el| {
                        if let Some(role) = el.get_attribute("data-newsman-role")
                            && let Some(css) = style(&el.tag_name(), &role)
                        {
                            el.remove_attribute("data-newsman-role");
                            el.set_attribute("class", &format!("nm-{role}"))?;
                            el.set_attribute("style", css)?;
                            match role.as_str() {
                                "masthead" | "masthead-rule" => {
                                    el.set_attribute("role", "presentation")?;
                                    el.set_attribute("width", "100%")?;
                                    el.set_attribute("cellspacing", "0")?;
                                    el.set_attribute("cellpadding", "0")?;
                                    if role == "masthead-rule" {
                                        el.set_attribute("aria-hidden", "true")?;
                                    }
                                }
                                "masthead-cell" | "issue-number" => {
                                    el.set_attribute("valign", "baseline")?
                                }
                                "rule-accent" => {
                                    el.set_attribute("width", "44")?;
                                    el.set_attribute("height", "3")?;
                                }
                                "engraving" => el.set_attribute("width", "100%")?,
                                _ => {}
                            }
                        }
                        Ok(())
                    }
                ),
            ],
            ..Default::default()
        },
    )
    .map_err(|_| AppError::invalid("Could not render the illustrated email layout."))?;
    if !marked {
        return Ok(None);
    }
    let (head, rest) = SHELL
        .split_once("<!--preheader-->")
        .expect("layout preheader slot");
    let (outer, end) = rest
        .split_once("<!--content-->")
        .expect("layout content slot");
    let head = head.replace("{{subject}}", &escape(subject));
    let postal = if footer.trim().is_empty() {
        String::new()
    } else {
        let lines = footer.lines().map(escape).collect::<Vec<_>>().join("<br>");
        format!(
            r#"<p class="nm-postal" style="margin:22px 0 0;padding:15px 0 0;border-top:1px solid #bac2bf;font:12px/1.55 Arial,Helvetica,sans-serif;color:#4d5757">{lines}</p>"#
        )
    };
    Ok(Some(format!(
        "{head}{preheader}{outer}{content}{postal}{end}"
    )))
}
