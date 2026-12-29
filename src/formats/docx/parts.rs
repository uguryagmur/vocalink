//! The parts of the package: a new file, styles, and putting it together.

use super::*;

/// A paragraph that owes nothing to an imported file.
pub(super) fn plain_paragraph(block: &Block, props: Props, rels: &mut Rels) -> String {
    let mut out = format!("<w:p>{}", props_xml("pPr", props, PPR));
    let mut open: Option<&str> = None;
    for run in &block.runs {
        let link = run.link.as_deref().filter(|l| safe_link(l));
        if link != open {
            if open.is_some() {
                out.push_str("</w:hyperlink>");
            }
            if let Some(url) = link {
                out.push_str(&link_tag(&rels.link(url)));
            }
            open = link;
        }
        let mut props = own_run_props(run);
        if link.is_some() {
            let style = r#"<w:rStyle w:val="Hyperlink"/>"#;
            props.push(("rStyle".into(), style.into()));
        }
        direct_run(&mut props, starts_rtl(&run.text));
        out.push_str("<w:r>");
        out.push_str(&props_xml("rPr", props, RPR));
        text_xml(&mut out, &run.text);
        out.push_str("</w:r>");
    }
    if open.is_some() {
        out.push_str("</w:hyperlink>");
    }
    out.push_str("</w:p>");
    out
}

pub(super) fn page_size_xml(s: &Settings) -> String {
    let (mut w, mut h) = page_twips(&s.page);
    let orient = if s.landscape {
        std::mem::swap(&mut w, &mut h);
        r#" w:orient="landscape""#
    } else {
        ""
    };
    format!(r#"<w:pgSz w:w="{w}" w:h="{h}"{orient}/>"#)
}

/// Sizes are relative to normal text, matching the editor's stylesheet.
pub(super) fn heading_style(kind: &str, s: &Settings) -> String {
    let (id, name, level, center) = match kind {
        "title" => ("Title", "Title", None, true),
        "h1" => ("Heading1", "heading 1", Some(0), false),
        "h2" => ("Heading2", "heading 2", Some(1), false),
        _ => ("Heading3", "heading 3", Some(2), false),
    };
    let scale = SCALES.iter().find(|s| s.0 == kind).map_or(1.0, |s| s.1);
    let size = (s.size * scale * 2.0).round() as u32;
    let outline = level.map_or(String::new(), |l| format!(r#"<w:outlineLvl w:val="{l}"/>"#));
    let jc = if center {
        r#"<w:jc w:val="center"/>"#
    } else {
        ""
    };
    format!(
        r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="120"/>{jc}{outline}</w:pPr><w:rPr><w:b/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr></w:style>"#
    )
}

pub(super) const LINK_STYLE: &str = r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#;

pub(super) fn styles_xml(s: &Settings) -> String {
    let font = esc(&s.font);
    let half = (s.size * 2.0).round() as u32;
    let mut styles = String::from(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#,
    );
    for kind in ["title", "h1", "h2", "h3"] {
        styles.push_str(&heading_style(kind, s));
    }
    styles.push_str(LINK_STYLE);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/><w:sz w:val="{half}"/><w:szCs w:val="{half}"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="360" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>{styles}</w:styles>"#
    )
}

pub(super) const STYLES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
const NUMBERING_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

fn declared(part: &str, kind: &str) -> String {
    format!(r#"<Override PartName="/{part}" ContentType="{kind}"/>"#)
}

pub(super) fn write_new(doc: &Doc) -> Result<Vec<u8>> {
    let (none, styles) = (Numbering::default(), Layouts::default());
    let mut lists = Lists::new(&none);
    let mut items: Vec<Item> = doc
        .blocks
        .iter()
        .map(|b| Item {
            list: b.list.as_ref(),
            own: None,
            state: State::New,
            chosen: None,
        })
        .collect();
    lists.assign(&mut items);
    let mut rels = Rels::read(None);
    rels.add_part("styles", "styles.xml");
    let numbering = lists.part(None).flatten();
    if numbering.is_some() {
        rels.add_part("numbering", "numbering.xml");
    }
    let body: String = doc
        .blocks
        .iter()
        .zip(&items)
        .map(|(block, item)| {
            let mut props = fresh_props(block, style_id(&block.style));
            lay_out(&mut props, block, None, &styles);
            if let (Some(list), Some(at)) = (item.chosen, &block.list) {
                set_list(&mut props, list, at.level.min(8), &styles);
            }
            plain_paragraph(block, props, &mut rels)
        })
        .collect();
    let margin = if page_twips(&doc.settings.page).0 < 10000 {
        1080
    } else {
        1440
    };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr>{}<w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        page_size_xml(&doc.settings)
    );
    let mut overrides = declared("word/styles.xml", STYLES_TYPE);
    if numbering.is_some() {
        overrides += &declared("word/numbering.xml", NUMBERING_TYPE);
    }
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{overrides}</Types>"#
    );
    let root = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let parts = [
        ("[Content_Types].xml", Some(types)),
        ("_rels/.rels", Some(root.to_string())),
        ("word/_rels/document.xml.rels", rels.changed()),
        ("word/document.xml", Some(document)),
        ("word/styles.xml", Some(styles_xml(&doc.settings))),
        ("word/numbering.xml", numbering),
    ];
    for (name, data) in parts {
        if let Some(data) = data {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(data.as_bytes())?;
        }
    }
    Ok(zip.finish()?.into_inner())
}

/// The original styles, plus any heading style it lacks and a changed font or
/// size for normal text.
pub(super) fn updated_styles(
    original: &str,
    doc: &Doc,
    parsed: &Parsed,
    linked: bool,
) -> Option<String> {
    let xml = parse_xml(original).ok()?;
    let root = xml.root_element();
    if root.lookup_prefix(W) != Some("w") {
        return None;
    }
    let mut out = original.to_string();
    let added: String = ["title", "h1", "h2", "h3"]
        .into_iter()
        .filter(|&k| !parsed.style_ids.contains_key(k) && doc.blocks.iter().any(|b| b.style == k))
        .map(|k| heading_style(k, &doc.settings))
        .chain((linked && parsed.link_styles.is_empty()).then(|| LINK_STYLE.to_string()))
        .collect();
    let end = out.rfind("</w:styles>")?;
    out.insert_str(end, &added);

    let (now, was) = (&doc.settings, &parsed.settings);
    if font_name(&now.font) != font_name(&was.font) || now.size != was.size {
        let normal = root.children().find(|n| {
            n.has_tag_name((W, "style"))
                && child(*n, "name")
                    .and_then(val)
                    .is_some_and(|v| v.eq_ignore_ascii_case("normal"))
        })?;
        let old = child(normal, "rPr");
        let mut props = props_of(old, original);
        props.retain(|(n, _)| !matches!(n.as_str(), "rFonts" | "sz" | "szCs"));
        props.extend(own_run_props(&Run {
            font: Some(now.font.clone()),
            size: Some(now.size),
            ..Run::default()
        }));
        let new = props_xml("rPr", props, RPR);
        // The insertion above is at the end, so these positions still hold.
        match old {
            Some(o) => out.replace_range(o.range(), &new),
            None => {
                let at = original[..normal.range().end].rfind("</w:style>")?;
                out.insert_str(at, &new);
            }
        }
    }
    Some(out)
}

pub(super) fn write_over(doc: &Doc, original: &[u8]) -> Result<(Vec<u8>, Vec<String>)> {
    let mut zip = ZipArchive::new(Cursor::new(original))?;
    let (parts, mut rels) = parts(&mut zip);
    let main = &parts.main;
    let body_xml = read_part(&mut zip, main)?;
    let styles = read_part(&mut zip, &parts.styles).unwrap_or_default();
    let numbering = read_part(&mut zip, &parts.numbering).ok();
    let parsed = parse(
        &body_xml,
        &styles,
        numbering.as_deref().unwrap_or_default(),
        &rels,
    )?;
    let xml = parse_xml(&body_xml)?;
    let root = xml.root_element();
    anyhow::ensure!(
        root.lookup_prefix(W) == Some("w"),
        "unusual namespace prefix"
    );

    // A document from before these fields must not remove them from its file.
    let mut doc = Cow::Borrowed(doc);
    if doc.fields < FIELDS {
        let file: Vec<Block> = parsed.paras.iter().map(|p| p.block.clone()).collect();
        anyhow::ensure!(
            carry(&mut doc.to_mut().blocks, &file),
            "comparing with the file took too long"
        );
    }
    let doc = &*doc;
    let body = rebuild(doc, &parsed, &mut rels, numbering.as_deref())?;
    let mut head = body_xml[..parsed.body.start].to_string();
    // New links are written with this prefix.
    if body.linked && root.lookup_namespace_uri(Some("r")) != Some(R) {
        anyhow::ensure!(
            root.lookup_namespace_uri(Some("r")).is_none(),
            "unusual namespace prefix"
        );
        let at = head
            .find("<w:document")
            .context("unusual namespace prefix")?;
        head.insert_str(at + "<w:document".len(), &format!(r#" xmlns:r="{R}""#));
    }
    let document = format!("{head}{}{}", body.xml, &body_xml[parsed.body.end..]);
    parse_xml(&document).context("the rebuilt file would be damaged")?;

    // Parts that change or are new.
    let mut changed: HashMap<String, String> = HashMap::from([(main.clone(), document)]);
    let mut overrides = String::new();
    let headings = doc.blocks.iter().any(|b| style_id(&b.style).is_some());
    if zip.index_for_name(&parts.styles).is_some() {
        if let Some(new) = updated_styles(&styles, doc, &parsed, body.linked) {
            changed.insert(parts.styles.clone(), new);
        }
    } else if headings || body.linked {
        // Without a style sheet headings would not stay headings.
        changed.insert(parts.styles.clone(), styles_xml(&doc.settings));
        rels.add_part("styles", "styles.xml");
        overrides += &declared(&parts.styles, STYLES_TYPE);
    }
    if let Some(new) = body.numbering {
        if !parts.numbered {
            rels.add_part("numbering", &format!("/{}", parts.numbering));
        }
        if zip.index_for_name(&parts.numbering).is_none() {
            overrides += &declared(&parts.numbering, NUMBERING_TYPE);
        }
        changed.insert(parts.numbering.clone(), new);
    }
    if let Some(new) = rels.changed() {
        changed.insert(parts.rels_name.clone(), new);
    }
    if !overrides.is_empty() {
        let name = "[Content_Types].xml";
        let types = read_part(&mut zip, name)?;
        let types = insert_last(&types, "Types", &overrides).context("unreadable package")?;
        changed.insert(name.to_string(), types);
    }

    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        let name = file.name()?.into_owned();
        match changed.remove(&name) {
            Some(data) => {
                out.start_file(name, SimpleFileOptions::default())?;
                out.write_all(data.as_bytes())?;
            }
            None => out.raw_copy_file(file)?,
        }
    }
    // Parts the original did not have at all, in a fixed order.
    let mut added: Vec<_> = changed.into_iter().collect();
    added.sort();
    for (name, data) in added {
        out.start_file(name, SimpleFileOptions::default())?;
        out.write_all(data.as_bytes())?;
    }
    Ok((
        out.finish()?.into_inner(),
        body.notes.into_iter().map(String::from).collect(),
    ))
}
