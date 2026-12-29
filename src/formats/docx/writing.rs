//! Saving on the original: its paragraphs rebuilt where the text changed.

use super::*;

const FIELD_STAYED: &str = "An automatic field stayed although its text was removed. Word may bring the text back; delete the field there.";

const BOUND_NOTE: &str = "A box in this file was filled from data kept elsewhere in it. That link was removed so that your text stays.";

/// What makes a content control show other words than those in it.
const LINKED: [&str; 3] = ["w:showingPlcHdr", "w:dataBinding", "w15:dataBinding"];

pub(super) struct OutPara {
    /// The original paragraph it replaces or follows; `None` goes into the body
    /// before the element at `before`.
    pub(super) home: Option<usize>,
    pub(super) before: usize,
    /// Set while it is exactly the original, which is then copied as it is.
    pub(super) verbatim: bool,
    pub(super) props: Props,
    pub(super) pieces: Vec<Out>,
    /// The block it shows, for its list; `None` when it shows none.
    pub(super) block: Option<usize>,
    /// The list it was in, or the one of the paragraph it was copied from.
    pub(super) own_list: Option<u32>,
    pub(super) state: State,
}

pub(super) struct Body {
    pub(super) xml: String,
    /// What `numbering.xml` has to gain.
    pub(super) numbering: Option<String>,
    /// Whether a link was written that the file did not have.
    pub(super) linked: bool,
    /// Things worth telling the user.
    pub(super) notes: BTreeSet<&'static str>,
}

pub(super) struct Builder<'a> {
    pub(super) parsed: &'a Parsed,
    pub(super) blocks: &'a [Block],
    pub(super) out: Vec<OutPara>,
    /// Pieces of the paragraph being put together.
    pub(super) pieces: Vec<Out>,
    /// A section break whose paragraph is gone, waiting for a new home.
    pub(super) section: Option<(String, String)>,
    /// The original paragraph whose first part has just been split off.
    pub(super) split: Option<usize>,
    pub(super) notes: BTreeSet<&'static str>,
    pub(super) rels: &'a mut Rels,
    pub(super) linked: bool,
    /// Where the content controls with new text begin.
    pub(super) filled: BTreeSet<usize>,
}

impl Builder<'_> {
    pub(super) fn style(&self, block: &Block) -> Option<String> {
        let kind = style_id(&block.style)?;
        let own = self.parsed.style_ids.get(block.style.as_str());
        Some(own.cloned().unwrap_or_else(|| kind.to_string()))
    }

    /// `wraps` with the link that `url` asks for. Links the editor does not
    /// show stay unless another one takes their place.
    pub(super) fn linked(
        &mut self,
        wraps: &Rc<Wraps>,
        url: Option<&str>,
        near: [Option<&Atom>; 2],
    ) -> Rc<Wraps> {
        let links = &self.parsed.links;
        let now = wraps.iter().find_map(|w| links.get(&*w.0));
        let url = url.filter(|u| safe_link(u));
        if now.map(String::as_str) == url {
            return wraps.clone();
        }
        let mut wraps = Wraps::clone(wraps);
        wraps.retain(|(tag, close, _)| match url {
            Some(_) => *close != "</w:hyperlink>",
            None => !links.contains_key(&**tag),
        });
        if let Some(url) = url {
            // The neighbours' own tag, with its tooltip and the like.
            let same = near.iter().flatten().flat_map(|a| a.wraps.iter());
            let tag = same
                .filter(|w| links.get(&*w.0).is_some_and(|u| u == url))
                .map(|w| w.0.clone())
                .next()
                .unwrap_or_else(|| {
                    self.linked = true;
                    link_tag(&self.rels.link(url)).into()
                });
            // A link may hold an insertion, not the other way round.
            let at = wraps.iter().position(|w| authored(w.1));
            wraps.insert(at.unwrap_or(wraps.len()), (tag, "</w:hyperlink>", 0));
        }
        Rc::new(wraps)
    }

    pub(super) fn in_table(&self, para: usize) -> bool {
        !self.parsed.tops[self.parsed.paras[para].top].paragraph
    }

    pub(super) fn push(&mut self, mut para: OutPara) {
        if let Some(section) = self.section.take() {
            // The break closes a section, so it goes on the last paragraph
            // written before the one that lost it.
            match self.out.last_mut() {
                Some(last) if last.props.iter().all(|(n, _)| n != "sectPr") => {
                    last.props.push(section);
                    last.verbatim = false;
                }
                _ => {
                    para.props.push(section);
                    para.verbatim = false;
                }
            }
        }
        self.out.push(para);
    }

    /// Ends block `b`. `old` is the original paragraph whose end it keeps, if
    /// any; otherwise `at` is where in the original this new end appears.
    pub(super) fn end_paragraph(&mut self, b: usize, old: Option<usize>, at: usize, mid: bool) {
        let parsed = self.parsed;
        let block = &self.blocks[b];
        let style = self.style(block);
        let pieces = std::mem::take(&mut self.pieces);
        if let Some(n) = old {
            let para = &parsed.paras[n];
            let s = &parsed.settings;
            let same = shape(block, s) == shape(&para.block, s)
                && pieces.len() == para.atoms.len()
                && pieces.iter().zip(&para.atoms).all(|(p, a)| {
                    let a = Out::of(a);
                    p.content == a.content && p.props == a.props
                });
            let mut props = paragraph_props(para, block, style.as_deref(), &parsed.layouts, false);
            let kept = block.style == para.block.style && block.list == para.block.list;
            // The second half of a split does not start a new page again.
            if self.split.take() == Some(n) {
                props.retain(|(name, _)| name != "pageBreakBefore");
            }
            self.push(OutPara {
                home: Some(n),
                before: para.top,
                verbatim: same,
                props,
                pieces,
                block: Some(b),
                own_list: list_of(&para.props, &parsed.layouts).0,
                state: if kept { State::Kept } else { State::Changed },
            });
            return;
        }
        let paras = &parsed.paras;
        // Splitting a paragraph: both halves look like it, and a section break
        // stays with the last one.
        if mid && at < paras.len() {
            let mut props =
                paragraph_props(&paras[at], block, style.as_deref(), &parsed.layouts, false);
            props.retain(|(n, _)| !matches!(n.as_str(), "sectPr" | "pPrChange"));
            unsigned_mark(&mut props);
            if self.split.replace(at) == Some(at) {
                props.retain(|(n, _)| n != "pageBreakBefore");
            }
            self.push(OutPara {
                home: Some(at),
                before: paras[at].top,
                verbatim: false,
                props,
                pieces,
                block: Some(b),
                own_list: list_of(&paras[at].props, &parsed.layouts).0,
                state: State::New,
            });
            return;
        }
        // A new paragraph between two: it carries on like the one before it,
        // as Enter does in Word.
        let prev = at.checked_sub(1).map(|i| (i, &paras[i]));
        let next = paras.get(at);
        let like = |p: &&Para| p.block.style == block.style;
        let alike = |p: &&Para| like(p) && p.block.list == block.list;
        let before_it = prev.map(|(_, p)| p);
        let model = before_it
            .filter(alike)
            .or_else(|| next.filter(alike))
            .or_else(|| before_it.filter(like))
            .or_else(|| next.filter(like));
        let own_list = model.and_then(|p| list_of(&p.props, &parsed.layouts).0);
        let props = match model {
            Some(para) => {
                let mut props =
                    paragraph_props(para, block, style.as_deref(), &parsed.layouts, true);
                props.retain(|(n, _)| {
                    !matches!(n.as_str(), "sectPr" | "pageBreakBefore" | "pPrChange")
                });
                unsigned_mark(&mut props);
                props
            }
            None => {
                let mut props = fresh_props(block, style.as_deref());
                lay_out(&mut props, block, None, &parsed.layouts);
                props
            }
        };
        // It belongs inside a table only when it is between two cells of one,
        // or right after a paragraph of one with more to come.
        let inside = prev.and_then(|(i, p)| {
            let same_table = self.in_table(i) && next.is_some_and(|n| n.top == p.top);
            same_table.then_some(i)
        });
        let before = next.map_or(parsed.tops.len(), |p| p.top);
        let home = inside.or_else(|| prev.map(|(i, _)| i).filter(|&i| !self.in_table(i)));
        self.push(OutPara {
            home,
            before,
            verbatim: false,
            props,
            pieces,
            block: Some(b),
            own_list,
            state: State::New,
        });
    }

    /// Compares a changed stretch of the original (`paras`) with the blocks
    /// that replace it.
    pub(super) fn stretch(&mut self, paras: Range<usize>, blocks: Range<usize>) -> Result<()> {
        let parsed = self.parsed;
        let s = &parsed.settings;
        // The old stream, remembering where each token came from.
        let mut old = Vec::new();
        let mut from = Vec::new();
        // Kept elements, each before the old token at its position.
        let mut marks: Vec<Vec<usize>> = vec![Vec::new()];
        let mut mark_atoms: Vec<&Atom> = Vec::new();
        for n in paras.clone() {
            let para = &parsed.paras[n];
            // Worked out once for characters that share their formatting.
            let mut last: Option<(&Rc<Run>, Look)> = None;
            for (i, atom) in para.atoms.iter().enumerate() {
                match atom.piece {
                    Piece::Char(c) => {
                        let look = match &last {
                            Some((f, look)) if Rc::ptr_eq(f, &atom.format) => look.clone(),
                            _ => shown(&atom.format, &para.block.style, s),
                        };
                        last = Some((&atom.format, look.clone()));
                        old.push(Token::Char(c, look));
                        from.push((n, i));
                        marks.push(Vec::new());
                    }
                    Piece::Opaque { .. } => {
                        marks
                            .last_mut()
                            .expect("never empty")
                            .push(mark_atoms.len());
                        mark_atoms.push(atom);
                    }
                }
            }
            old.push(Token::End);
            from.push((n, para.atoms.len()));
            marks.push(Vec::new());
        }
        let mut new = Vec::new();
        let mut to = Vec::new();
        for b in blocks {
            let block = &self.blocks[b];
            for run in &block.runs {
                let format = shown(run, &block.style, s);
                for c in run.text.chars() {
                    new.push(Token::Char(c, format.clone()));
                    to.push((b, Some((run, c))));
                }
            }
            new.push(Token::End);
            to.push((b, None));
        }

        let steps = steps(&old, &new, LONGEST_COMPARISON)
            .context("comparing with the file took too long")?;
        let mut deleted = vec![false; old.len()];
        for (step, o, _) in &steps {
            if *step == Step::Replaced {
                o.clone().for_each(|i| deleted[i] = true);
                for i in o.clone() {
                    let (n, a) = from[i];
                    if let Some(atom) = parsed.paras[n].atoms.get(a) {
                        self.edited(&atom.wraps);
                    }
                }
            }
        }
        let kept = places(&old, &new, &steps, &marks, |m| match &mark_atoms[m].piece {
            Piece::Opaque { xml, .. } => Side::of(&parsed.body_xml[xml.clone()]),
            Piece::Char(_) => Side::Behind,
        });
        // Where the visible words of each open field begin, once they do.
        let mut fields: Vec<Option<usize>> = Vec::new();
        for (p, at_mark) in marks.iter().enumerate() {
            let gone = |i: usize| i < deleted.len() && deleted[i];
            let visible = ["footnoteReference", "endnoteReference", "drawing", "pict"];
            let alone = gone(p) && (p == 0 || gone(p - 1));
            let holds = |names: &[&str]| {
                at_mark.iter().any(|&m| match &mark_atoms[m].piece {
                    Piece::Opaque { xml, .. } => names
                        .iter()
                        .any(|k| parsed.body_xml[xml.clone()].contains(k)),
                    Piece::Char(_) => false,
                })
            };
            if alone && holds(&visible) {
                self.notes.insert(
                    "A footnote or picture stayed although the text around it was removed.",
                );
            }
            // A table of contents ends in a paragraph of its own: that its end is
            // not seen here says nothing.
            if alone && holds(&["instrText"]) {
                self.notes.insert(FIELD_STAYED);
            }
            for &m in at_mark {
                let Piece::Opaque { xml, .. } = &mark_atoms[m].piece else {
                    continue;
                };
                let words = match attr(&parsed.body_xml[xml.clone()], "w:fldCharType") {
                    Some("begin") => {
                        fields.push(None);
                        continue;
                    }
                    Some("separate") => {
                        if let Some(open) = fields.last_mut() {
                            *open = Some(p);
                        }
                        continue;
                    }
                    Some("end") => match fields.pop() {
                        Some(open) => open.unwrap_or(p)..p,
                        // It began before what was changed.
                        None => continue,
                    },
                    _ => continue,
                };
                let mut words = words.filter(|&i| old[i] != Token::End).peekable();
                // One that shows nothing goes by the text around it.
                let removed = match words.peek() {
                    Some(_) => words.all(gone),
                    None => alone,
                };
                if removed {
                    self.notes.insert(FIELD_STAYED);
                }
            }
        }

        // Kept elements go out when the new stream reaches their place.
        let mut placed = 0;
        let mut place = |builder: &mut Self, upto: usize| {
            while placed < kept.len() && kept[placed] <= upto {
                builder.pieces.push(Out::of(mark_atoms[placed]));
                placed += 1;
            }
        };
        let atom_at = |i: usize| {
            let (n, a) = from[i];
            parsed.paras[n].atoms.get(a)
        };
        // Made once for each stretch of typed text that shares it.
        type Near = Option<(*const Props, *const Run)>;
        type Typed = (Near, bool, *const Run, Option<bool>, bool, Rc<Props>);
        let mut typed: Option<Typed> = None;
        let mut linked: Option<(*const Run, Rc<Wraps>, Rc<Wraps>)> = None;
        // Whether the paragraph being built already holds original characters.
        let mut started = false;

        for (step, o, n) in steps {
            // Removed text: its section break must survive.
            if step == Step::Replaced {
                for i in o.clone() {
                    if old[i] == Token::End {
                        let section = parsed.paras[from[i].0]
                            .props
                            .iter()
                            .find(|(name, _)| name == "sectPr");
                        if let Some(section) = section {
                            self.section = Some(section.clone());
                        }
                    }
                }
            }
            // Text that replaces text in one wrapper (a content control, a
            // field) stays in it.
            let mut replaced = (step == Step::Replaced)
                .then(|| o.clone())
                .into_iter()
                .flatten()
                .filter(|&i| matches!(old[i], Token::Char(..)))
                .filter_map(atom_at)
                .map(|a| &a.wraps);
            let shared = replaced
                .next()
                .filter(|first| replaced.all(|w| w == *first))
                .map(unsigned);
            let at = o.end;
            let para = from.get(at).map_or(paras.end, |f| f.0);
            // The direction of typed text is that of its own letters.
            let letters: Vec<char> = to[n.clone()]
                .iter()
                .map(|t| t.1.map_or('\n', |(_, c)| c))
                .collect();
            let start = n.start;
            let rtls = directions(&letters);
            for (k, j) in n.enumerate() {
                place(self, j);
                // The character this one was, if it was one.
                let was = (step != Step::Replaced).then(|| o.start + k);
                let (b, ch) = to[j];
                let Some((run, c)) = ch else {
                    match was {
                        Some(i) => {
                            let para = from[i].0;
                            self.end_paragraph(b, Some(para), para, false);
                        }
                        None => {
                            // In the middle of an original paragraph this is
                            // a split.
                            let mid = started
                                || (at < old.len()
                                    && at > 0
                                    && matches!(old[at - 1], Token::Char(..)));
                            self.end_paragraph(b, None, para, mid);
                        }
                    }
                    started = false;
                    continue;
                };
                if step == Step::Same {
                    let atom = atom_at(o.start + k).expect("a character has an atom");
                    let piece = Out::of(atom);
                    self.pieces.push(piece);
                    started = true;
                    continue;
                }
                let block = &self.blocks[b];
                // The same letter as before, only formatted or capitalised
                // differently: build on what it had.
                let twin = was.and_then(atom_at);
                // The neighbours in the original paragraph at this position.
                let at = was.map_or(at, |i| i + 1);
                let before = (at > 0 && matches!(old[at - 1], Token::Char(..)))
                    .then(|| atom_at(at - 1))
                    .flatten();
                let after = (at < old.len() && matches!(old[at], Token::Char(..)))
                    .then(|| atom_at(at))
                    .flatten();
                let inside = twin.is_some()
                    || matches!((before, after), (Some(a), Some(z)) if a.props == z.props);
                // Another letter than the one it was built on is the user's.
                let typed_now = twin.is_none_or(|t| !matches!(t.piece, Piece::Char(x) if x == c));
                let wraps = match (twin, &shared, before, after) {
                    (Some(t), ..) if !typed_now => t.wraps.clone(),
                    (Some(t), ..) => unsigned(&t.wraps),
                    (_, Some(shared), ..) => shared.clone(),
                    (.., Some(a), Some(z)) if unsigned(&a.wraps) == unsigned(&z.wraps) => {
                        unsigned(&a.wraps)
                    }
                    _ => Rc::default(),
                };
                if typed_now {
                    self.edited(&wraps);
                }
                let ptr = std::ptr::from_ref(run);
                let wraps = match &linked {
                    Some((r, from, to)) if *r == ptr && Rc::ptr_eq(from, &wraps) => to.clone(),
                    _ => {
                        let to = self.linked(&wraps, run.link.as_deref(), [before, after]);
                        linked = Some((ptr, wraps, to.clone()));
                        to
                    }
                };
                // A new paragraph takes after the text around it.
                let letter = |a: &&Atom| matches!(a.piece, Piece::Char(_));
                let near = twin.or(before).or(after).or_else(|| {
                    let (earlier, later) = parsed.paras.split_at(para.min(parsed.paras.len()));
                    let last = earlier.iter().rev().take(3);
                    last.flat_map(|p| p.atoms.iter().rev())
                        .find(letter)
                        .or_else(|| later.iter().take(3).flat_map(|p| &p.atoms).find(letter))
                });
                let base = parsed
                    .paras
                    .get(para.min(parsed.paras.len().saturating_sub(1)))
                    .filter(|p| p.block.style == block.style)
                    .map(|p| p.base.clone())
                    .unwrap_or_default();
                // All that is taken from the neighbour, and shared by its run:
                // a copy for every character would use up the memory.
                let key = near.map(|a| (Rc::as_ptr(&a.props), Rc::as_ptr(&a.format)));
                let rtl = rtls[j - start];
                let props = match &typed {
                    Some((n, i, r, d, t, props))
                        if (*n, *i, *r, *d, *t)
                            == (key, inside, std::ptr::from_ref(run), rtl, typed_now) =>
                    {
                        props.clone()
                    }
                    _ => {
                        let styles = &parsed.link_styles;
                        let style = &block.style;
                        let mut props = new_props(near, inside, run, style, &base, s, styles);
                        // Its direction is that of its own letters, not of the
                        // neighbour's.
                        direct_run(&mut props, rtl);
                        if typed_now {
                            props.retain(|(n, _)| n != "rPrChange");
                        }
                        let props = Rc::new(props);
                        typed = Some((key, inside, run, rtl, typed_now, props.clone()));
                        props
                    }
                };
                self.pieces.push(Out {
                    wraps,
                    props,
                    content: Ok(c),
                    in_run: true,
                });
            }
        }
        place(self, new.len());
        // Kept elements after the last paragraph end join the previous one.
        if !self.pieces.is_empty() {
            let left = std::mem::take(&mut self.pieces);
            match self.out.last_mut() {
                Some(last) => {
                    last.pieces.extend(left);
                    last.verbatim = false;
                }
                None => self.pieces = left,
            }
        }
        Ok(())
    }

    /// A new first or last paragraph of a cell would else go where one
    /// between two cells goes, or behind the table.
    fn keep_in_frame(&mut self, first: usize, paras: Range<usize>) {
        let mut frames = self.parsed.paras[paras.clone()].iter().map(|p| p.frame);
        let Some(Some(frame)) = frames.next() else {
            return;
        };
        if frames.any(|f| f != Some(frame)) {
            return;
        }
        let mut last = paras.start;
        for out in &mut self.out[first..] {
            match out.home {
                Some(home) if paras.contains(&home) => last = home,
                _ => {
                    out.home = Some(last);
                    out.before = self.parsed.paras[last].top;
                }
            }
        }
    }

    /// The content controls among `wraps` have other text than before.
    fn edited(&mut self, wraps: &Wraps) {
        for (tag, close, place) in wraps {
            if *close != "</w:sdtContent></w:sdt>" {
                continue;
            }
            if self.filled.insert(*place) && tag.contains("dataBinding") {
                self.notes.insert(BOUND_NOTE);
            }
        }
    }
}

pub(super) fn rebuild(
    doc: &Doc,
    parsed: &Parsed,
    rels: &mut Rels,
    numbering: Option<&str>,
) -> Result<Body> {
    let s = &parsed.settings;
    let xml = parsed.body_xml.as_str();
    let mut b = Builder {
        parsed,
        blocks: &doc.blocks,
        out: Vec::new(),
        pieces: Vec::new(),
        section: None,
        split: None,
        notes: BTreeSet::new(),
        rels,
        linked: false,
        filled: BTreeSet::new(),
    };

    // First match whole unchanged paragraphs, then look inside what is left.
    let old: Vec<Shape> = parsed.paras.iter().map(|p| shape(&p.block, s)).collect();
    let new: Vec<Shape> = doc.blocks.iter().map(|x| shape(x, s)).collect();
    let ops = diff(&old, &new, Duration::from_secs(3));
    // Rough matches would mislead: then everything is compared letter by letter.
    let ops = ops.unwrap_or_else(|| {
        vec![DiffOp::Replace {
            old_index: 0,
            old_len: old.len(),
            new_index: 0,
            new_len: new.len(),
        }]
    });
    let (plan, unclear) = plan(&parsed.paras, &old, &new, &ops);
    if unclear {
        b.notes.insert(UNCLEAR_CELL);
    }
    for part in plan {
        match part {
            Part::Copy(i, j) => {
                // Anything left over from before goes in front.
                b.pieces.extend(parsed.paras[i].atoms.iter().map(Out::of));
                b.end_paragraph(j, Some(i), i, false);
            }
            Part::Change(o, n) => {
                let first = b.out.len();
                b.stretch(o.clone(), n)?;
                b.keep_in_frame(first, o);
            }
        }
    }
    // A section break left over after the last paragraph, or kept elements
    // with no paragraph at all.
    if b.section.is_some() || !b.pieces.is_empty() {
        let pieces = std::mem::take(&mut b.pieces);
        b.push(OutPara {
            home: None,
            before: parsed.tops.len(),
            verbatim: false,
            props: Props::new(),
            pieces,
            block: None,
            own_list: None,
            state: State::Kept,
        });
    }

    // Which list each paragraph that is new or changed belongs to.
    for para in &mut b.out {
        for piece in &mut para.pieces {
            if piece.wraps.iter().any(|w| b.filled.contains(&w.2)) {
                let mut wraps = Wraps::clone(&piece.wraps);
                for (tag, _, place) in &mut wraps {
                    if b.filled.contains(place) {
                        *tag = without(tag, &LINKED).into();
                    }
                }
                piece.wraps = Rc::new(wraps);
            }
        }
    }
    let mut lists = Lists::new(&parsed.numbering);
    let list_at = |p: &OutPara| p.block.and_then(|n| doc.blocks[n].list.as_ref());
    let mut items: Vec<Item> = b
        .out
        .iter()
        .map(|p| Item {
            list: list_at(p),
            own: p.own_list,
            state: p.state,
            chosen: None,
        })
        .collect();
    lists.assign(&mut items);
    let chosen: Vec<Option<u32>> = items.iter().map(|i| i.chosen).collect();
    for (para, chosen) in b.out.iter_mut().zip(chosen) {
        let (Some(list), Some(at)) = (chosen, list_at(para)) else {
            continue;
        };
        let level = at.level.min(8);
        let (had, had_level) = list_of(&para.props, &parsed.layouts);
        let moved =
            para.state != State::Kept && (had != Some(list) || had_level.unwrap_or(0) != level);
        if moved {
            set_list(&mut para.props, list, level, &parsed.layouts);
            para.verbatim = false;
        }
    }

    let mut written = Written::after(xml);
    let mut write = |p: &OutPara| {
        if p.verbatim {
            return xml[parsed.paras[p.home.expect("original")].xml.clone()].to_string();
        }
        format!(
            "<w:p>{}{}</w:p>",
            props_xml("pPr", p.props.clone(), PPR),
            runs_xml(&p.pieces, xml, &mut written)
        )
    };

    // Body elements without paragraphs keep their place.
    let empty: Vec<usize> = (0..parsed.tops.len())
        .filter(|&t| parsed.paras.iter().all(|p| p.top != t))
        .collect();
    let mut next_empty = 0;
    let mut out = String::new();
    let mut keep_empty = |out: &mut String, upto: usize| {
        while next_empty < empty.len() && empty[next_empty] < upto {
            out.push_str(&xml[parsed.tops[empty[next_empty]].xml.clone()]);
            next_empty += 1;
        }
    };
    let container = |p: &OutPara| {
        let top = parsed.paras[p.home?].top;
        (!parsed.tops[top].paragraph).then_some(top)
    };
    let mut done = BTreeSet::new();
    let mut i = 0;
    while i < b.out.len() {
        let para = &b.out[i];
        let Some(t) = container(para) else {
            keep_empty(
                &mut out,
                para.home.map_or(para.before, |n| parsed.paras[n].top),
            );
            out.push_str(&write(para));
            i += 1;
            continue;
        };
        keep_empty(&mut out, t);
        let end = i + b.out[i..]
            .iter()
            .take_while(|p| container(p) == Some(t))
            .count();
        if !done.insert(t) {
            b.out[i..end].iter().for_each(|p| out.push_str(&write(p)));
            b.notes
                .insert("Part of a table is now ordinary paragraphs.");
            i = end;
            continue;
        }
        // Put each paragraph, and any added after it, where it was.
        let mut replace: HashMap<usize, String> = HashMap::new();
        for p in &b.out[i..end] {
            let text = write(p);
            replace
                .entry(p.home.expect("in a table"))
                .or_default()
                .push_str(&text);
        }
        let range = parsed.tops[t].xml.clone();
        // A content control around whole paragraphs, filled from data: with
        // the link left, the old words would come back.
        let mut same: HashMap<usize, bool> = HashMap::new();
        for p in &b.out[i..end] {
            let home = p.home.expect("in a table");
            let alone = !same.contains_key(&home);
            same.insert(home, alone && p.verbatim);
        }
        let paras = parsed.paras.iter().enumerate();
        let edited: Vec<usize> = paras
            .filter(|(n, para)| para.top == t && same.get(n) != Some(&true))
            .map(|(_, para)| para.xml.start)
            .collect();
        let changed = |xml: &Range<usize>| {
            let first = edited.partition_point(|&at| at < xml.start);
            edited.get(first).is_some_and(|at| xml.contains(at))
        };
        let filled: Vec<&Boxed> = parsed
            .boxes
            .iter()
            .filter(|b| range.start <= b.xml.start && b.xml.end <= range.end)
            .filter(|b| changed(&b.xml))
            .collect();
        let between = |gap: Range<usize>| {
            let mut text = String::new();
            let mut at = gap.start;
            for b in filled.iter().filter(|b| gap.contains(&b.head.start)) {
                text.push_str(&xml[at..b.head.start]);
                text.push_str(&without(&xml[b.head.clone()], &LINKED));
                at = b.head.end;
            }
            text.push_str(&xml[at..gap.end]);
            text
        };
        let bound = |b: &&Boxed| xml[b.head.clone()].contains("dataBinding");
        if filled.iter().any(bound) {
            b.notes.insert(BOUND_NOTE);
        }
        let mut at = range.start;
        let mut table = String::new();
        let mut cells_done = BTreeSet::new();
        for (n, para) in parsed.paras.iter().enumerate() {
            // Text boxes nest paragraphs; only the outer one is replaced.
            if para.top != t || para.xml.start < at {
                continue;
            }
            table.push_str(&between(at..para.xml.start));
            match replace.get(&n) {
                Some(new) => table.push_str(new),
                None => {
                    let survivor = parsed
                        .paras
                        .iter()
                        .enumerate()
                        .any(|(m, q)| q.cell == para.cell && replace.contains_key(&m));
                    if let Some(cell) = para.cell {
                        if !survivor && cells_done.insert(cell) {
                            table.push_str("<w:p/>");
                        }
                    }
                }
            }
            at = para.xml.end;
        }
        table.push_str(&between(at..range.end));
        // Word insists that a cell ends with a paragraph.
        out.push_str(&table.replace("</w:tbl></w:tc>", "</w:tbl><w:p/></w:tc>"));
        i = end;
    }
    keep_empty(&mut out, parsed.tops.len());

    if let Some(section) = &parsed.section {
        let mut sect = xml[section.clone()].to_string();
        let now = &doc.settings;
        if (&now.page, now.landscape) != (&s.page, s.landscape) {
            if let Some(size) = &parsed.page_size {
                sect.replace_range(
                    size.start - section.start..size.end - section.start,
                    &page_size_xml(now),
                );
            }
        }
        out.push_str(&sect);
    }
    let numbering = lists
        .part(numbering)
        .context("the lists of this file cannot be added to")?;
    Ok(Body {
        xml: out,
        numbering,
        linked: b.linked,
        notes: b.notes,
    })
}
