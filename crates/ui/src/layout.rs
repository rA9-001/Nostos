//! Sizes and places. One pass down with limits, one answer back up; children are placed relative
//! to their parent. A container that sizes itself to its content lays out once more those
//! children that have to be stretched to the size that came out.

use crate::el::{El, Kind};
use crate::geometry::Size;
use crate::paint::{Memory, TextStyle, Texts};
use crate::style::Align;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub min_w: f32,
    pub max_w: f32,
    pub min_h: f32,
    pub max_h: f32,
}

impl Limits {
    pub fn tight(w: f32, h: f32) -> Self {
        Self { min_w: w, max_w: w, min_h: h, max_h: h }
    }
}

/// Font settings handed down from parent to child.
#[derive(Clone, Copy)]
pub(crate) struct Inherited {
    pub size: f32,
    pub weight: u16,
    pub mono: bool,
}

impl Inherited {
    pub fn with<S>(self, el: &El<S>) -> Self {
        Self {
            size: el.font.size.unwrap_or(self.size),
            weight: el.font.weight.unwrap_or(self.weight),
            mono: self.mono || el.font.mono,
        }
    }

    pub fn style<S>(self, el: &El<S>) -> TextStyle {
        TextStyle {
            size: self.size,
            weight: self.weight,
            mono: self.mono,
            spacing: el.font.spacing,
            line_height: el.font.line_height,
            wrap: el.wrap_text,
            align: el.text_align,
        }
    }
}

pub(crate) fn mix(a: u64, b: u64) -> u64 {
    (a.rotate_left(5) ^ b).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23)
}

/// The scroll bar's strip, kept free beside content that is taller than its area.
pub(crate) const BAR: f32 = 12.0;

pub(crate) struct Layout<'t> {
    pub texts: &'t mut Texts,
    pub memory: &'t mut Memory,
}

/// How much of `left` one unit of `grow` gets. What a child may not take, the others do.
fn share_of<S>(children: &[El<S>], left: f32, across: bool) -> f32 {
    let growing = || children.iter().filter(|c| c.grow > 0.0);
    let mut share = left / growing().map(|c| c.grow).sum::<f32>();
    loop {
        let (mut rest, mut weights) = (left, 0.0);
        for c in growing() {
            let most = if across { c.max_w } else { c.max_h };
            if most <= share * c.grow { rest -= most } else { weights += c.grow }
        }
        let next = rest / weights;
        if weights == 0.0 || next <= share + 0.01 {
            return share;
        }
        share = next;
    }
}

impl Layout<'_> {
    pub fn run<S>(&mut self, el: &mut El<S>, id: u64, limits: Limits, inherited: Inherited) -> Size {
        let font = inherited.with(el);
        let clamp = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);

        // This element's own wishes, inside what the parent allows.
        let max_w = limits.max_w.min(el.max_w);
        let max_h = limits.max_h.min(el.max_h);
        let min_w = limits.min_w.max(el.min_w).min(max_w);
        let min_h = limits.min_h.max(el.min_h).min(max_h);
        let own = Limits {
            min_w: el.w.map_or(min_w, |w| w.min(max_w)),
            max_w: el.w.map_or(max_w, |w| w.min(max_w)),
            min_h: el.h.map_or(min_h, |h| h.min(max_h)),
            max_h: el.h.map_or(max_h, |h| h.min(max_h)),
        };
        let pad = el.pad;
        let inner = Limits {
            min_w: (own.min_w - pad.across()).max(0.0),
            max_w: (own.max_w - pad.across()).max(0.0),
            min_h: (own.min_h - pad.down()).max(0.0),
            max_h: (own.max_h - pad.down()).max(0.0),
        };

        let content = match &el.kind {
            Kind::Row => self.flex(el, id, inner, font, true),
            Kind::Col => self.flex(el, id, inner, font, false),
            Kind::Stack => self.stack(el, id, inner, font),
            Kind::Wrap => self.wrap(el, id, inner, font),
            Kind::Grid(n) => {
                let n = *n;
                self.grid(el, id, n, inner, font)
            }
            Kind::Fit(build) => {
                el.children = vec![build(inner.max_w)];
                self.stack(el, id, inner, font)
            }
            Kind::Text(text) => self.texts.measure(text, font.style(el), inner.max_w),
            Kind::Input { .. } => {
                let style = TextStyle { wrap: false, ..font.style(el) };
                let h = self.texts.measure("Ag", style, f32::INFINITY).h;
                Size { w: if inner.max_w.is_finite() { inner.max_w } else { 160.0 }, h }
            }
            Kind::Scroll => self.scroll(el, id, inner, font),
            Kind::List { .. } => self.list(el, id, inner, font),
            Kind::Path(_) | Kind::Image(_) | Kind::Ring => Size::default(),
            Kind::Progress(_) => Size { w: if inner.max_w.is_finite() { inner.max_w } else { 120.0 }, h: 4.0 },
        };

        let size = Size {
            w: clamp(content.w + pad.across(), own.min_w, own.max_w),
            h: clamp(content.h + pad.down(), own.min_h, own.max_h),
        };
        el.rect.w = size.w;
        el.rect.h = size.h;
        size
    }

    fn child_id<S>(child: &El<S>, parent: u64, index: usize) -> u64 {
        child.key.unwrap_or_else(|| mix(parent, index as u64 + 1))
    }

    fn flex<S>(&mut self, el: &mut El<S>, id: u64, lim: Limits, font: Inherited, across: bool) -> Size {
        let align = el.align.unwrap_or(if across { Align::Center } else { Align::Stretch });
        let gaps = el.gap * el.children.len().saturating_sub(1) as f32;
        // "main" is the direction children run in, "cross" the other one.
        let (min_main, max_main, min_cross, max_cross) = if across {
            (lim.min_w, lim.max_w, lim.min_h, lim.max_h)
        } else {
            (lim.min_h, lim.max_h, lim.min_w, lim.max_w)
        };
        let bounded = max_main.is_finite();
        let tight = bounded && min_main >= max_main;
        let cross_tight = max_cross.is_finite() && min_cross >= max_cross;
        let limits = |lo: f32, hi: f32, cross_lo: f32, cross_hi: f32| {
            let (lo, hi, cross_lo, cross_hi) = (lo.max(0.0), hi.max(0.0), cross_lo.max(0.0), cross_hi.max(0.0));
            if across {
                Limits { min_w: lo, max_w: hi, min_h: cross_lo, max_h: cross_hi }
            } else {
                Limits { min_w: cross_lo, max_w: cross_hi, min_h: lo, max_h: hi }
            }
        };

        let margins = |c: &El<S>| {
            if across { (c.margin.across(), c.margin.down()) } else { (c.margin.down(), c.margin.across()) }
        };
        let mut used = gaps;
        let mut weights = 0.0;
        for c in &el.children {
            used += margins(c).0;
            weights += c.grow;
        }
        let stretched = |c: &El<S>| c.align_self.unwrap_or(align) == Align::Stretch;
        let mut cross = 0.0f32;

        for pass in 0..2 {
            let share = if weights > 0.0 { share_of(&el.children, (max_main - used).max(0.0), across) } else { 0.0 };
            for (i, c) in el.children.iter_mut().enumerate() {
                let grows = c.grow > 0.0 && bounded;
                if grows != (pass == 1) {
                    continue;
                }
                let (_, mc) = margins(c);
                let hi = if grows { share * c.grow } else { (max_main - used).max(0.0) };
                let lo = if grows && tight { hi } else { 0.0 };
                let cross_lo = if cross_tight && stretched(c) { max_cross - mc } else { 0.0 };
                let cid = Self::child_id(c, id, i);
                let s = self.run(c, cid, limits(lo, hi, cross_lo, max_cross - mc), font);
                let (m, x) = if across { (s.w, s.h) } else { (s.h, s.w) };
                if !grows {
                    used += m;
                }
                cross = cross.max(x + mc);
            }
            if weights == 0.0 || !bounded {
                break;
            }
        }
        let cross = cross.max(min_cross);

        let mut total = gaps;
        for (i, c) in el.children.iter_mut().enumerate() {
            let (mm, mc) = margins(c);
            let (m, x) = if across { (c.rect.w, c.rect.h) } else { (c.rect.h, c.rect.w) };
            if !cross_tight && stretched(c) && (x + mc - cross).abs() > 0.01 && !matches!(c.kind, Kind::Text(_)) {
                let cid = Self::child_id(c, id, i);
                let want = cross - mc;
                // Its length may change too: a paragraph inside it wraps at another width.
                let (lo, hi) = if across { (m, m) } else { (if c.grow > 0.0 { m } else { 0.0 }, f32::INFINITY) };
                self.run(c, cid, limits(lo, hi, want, want), font);
            }
            total += mm + if across { c.rect.w } else { c.rect.h };
        }

        let length = total.max(min_main).min(max_main);
        let mut at = match el.justify {
            Align::Center => ((length - total) / 2.0).max(0.0),
            Align::End => (length - total).max(0.0),
            _ => 0.0,
        };
        for c in &mut el.children {
            let m = c.margin;
            let place = |size: f32, before: f32, after: f32| match c.align_self.unwrap_or(align) {
                Align::Center => before + ((cross - before - after - size) / 2.0).max(0.0),
                Align::End => (cross - after - size).max(before),
                _ => before,
            };
            if across {
                c.rect.x = el.pad.l + at + m.l;
                c.rect.y = el.pad.t + place(c.rect.h, m.t, m.b);
                at += c.rect.w + m.across() + el.gap;
            } else {
                c.rect.x = el.pad.l + place(c.rect.w, m.l, m.r);
                c.rect.y = el.pad.t + at + m.t;
                at += c.rect.h + m.down() + el.gap;
            }
        }
        if across { Size { w: total, h: cross } } else { Size { w: cross, h: total } }
    }

    fn stack<S>(&mut self, el: &mut El<S>, id: u64, lim: Limits, font: Inherited) -> Size {
        let mut size = Size { w: lim.min_w, h: lim.min_h };
        for pass in 0..2 {
            for (i, c) in el.children.iter_mut().enumerate() {
                let m = c.margin;
                let free_x = c.align_self.is_some_and(|a| a != Align::Stretch);
                let free_y = el.justify != Align::Start || el.align.is_some_and(|a| a != Align::Stretch);
                let (w, h) = (size.w - m.across(), size.h - m.down());
                let limits = Limits {
                    min_w: if free_x || pass == 0 { 0.0 } else { w.max(0.0) },
                    max_w: if pass == 0 { lim.max_w - m.across() } else { w.max(0.0) }.max(0.0),
                    min_h: if free_y || pass == 0 { 0.0 } else { h.max(0.0) },
                    max_h: if pass == 0 { lim.max_h - m.down() } else { h.max(0.0) }.max(0.0),
                };
                // Bounded already: the first pass would only find out what is known.
                let known = lim.min_w >= lim.max_w && lim.min_h >= lim.max_h;
                if pass == 0 && known {
                    continue;
                }
                let cid = Self::child_id(c, id, i);
                let s = self.run(c, cid, limits, font);
                if pass == 0 {
                    size.w = size.w.max(s.w + m.across());
                    size.h = size.h.max(s.h + m.down());
                }
            }
        }
        for c in &mut el.children {
            let m = c.margin;
            let place = |align: Align, room: f32, size: f32, before: f32, after: f32| match align {
                Align::Center => before + (room - before - after - size) / 2.0,
                Align::End => room - after - size,
                _ => before,
            };
            let down = el.align.unwrap_or(el.justify);
            c.rect.x = el.pad.l + place(c.align_self.unwrap_or(Align::Stretch), size.w, c.rect.w, m.l, m.r);
            c.rect.y = el.pad.t + place(down, size.h, c.rect.h, m.t, m.b);
        }
        size
    }

    /// Lines of children. One that grows counts with its smallest width, and then takes what its
    /// line has left.
    fn wrap<S>(&mut self, el: &mut El<S>, id: u64, lim: Limits, font: Inherited) -> Size {
        let loose = |w: f32| Limits { min_w: 0.0, max_w: w, min_h: 0.0, max_h: f32::INFINITY };
        for (i, c) in el.children.iter_mut().enumerate() {
            if c.grow > 0.0 {
                c.rect.w = c.min_w;
            } else {
                let cid = Self::child_id(c, id, i);
                self.run(c, cid, loose((lim.max_w - c.margin.across()).max(0.0)), font);
            }
        }

        let (mut y, mut width, mut start) = (0.0f32, 0.0f32, 0);
        while start < el.children.len() {
            let (mut end, mut full) = (start, 0.0f32);
            while let Some(c) = el.children.get(end) {
                let with = full + if end > start { el.gap } else { 0.0 } + c.rect.w + c.margin.across();
                if end > start && with > lim.max_w + 0.01 {
                    break;
                }
                (full, end) = (with, end + 1);
            }
            let children = &mut el.children[start..end];
            let weights: f32 = children.iter().map(|c| c.grow).sum();
            let left = if lim.max_w.is_finite() { (lim.max_w - full).max(0.0) } else { 0.0 };
            let (mut x, mut line) = (0.0f32, 0.0f32);
            for (i, c) in children.iter_mut().enumerate() {
                if c.grow > 0.0 {
                    let w = c.rect.w + left * c.grow / weights;
                    let cid = Self::child_id(c, id, start + i);
                    self.run(c, cid, Limits { min_w: w, ..loose(w) }, font);
                }
                let m = c.margin;
                c.rect.x = el.pad.l + x + m.l;
                c.rect.y = el.pad.t + y + m.t;
                x += c.rect.w + m.across() + el.gap;
                line = line.max(c.rect.h + m.down());
            }
            width = width.max(x - el.gap);
            y += line + el.gap;
            start = end;
        }
        Size { w: width, h: (y - el.gap).max(0.0) }
    }

    fn grid<S>(&mut self, el: &mut El<S>, id: u64, columns: usize, lim: Limits, font: Inherited) -> Size {
        let width = if lim.max_w.is_finite() { lim.max_w } else { 240.0 * columns as f32 };
        let cell = ((width - el.gap * (columns - 1) as f32) / columns as f32).max(0.0);
        let mut y = 0.0;
        let (gap, pad) = (el.gap, el.pad);
        let rows = el.children.len().div_ceil(columns);
        for (r, cells) in el.children.chunks_mut(columns).enumerate() {
            let mut tallest = 0.0f32;
            for pass in 0..2 {
                for (i, c) in cells.iter_mut().enumerate() {
                    let m = c.margin;
                    let w = (cell - m.across()).max(0.0);
                    let cid = Self::child_id(c, id, r * columns + i);
                    if pass == 0 {
                        let s = self.run(c, cid, Limits { min_w: w, max_w: w, min_h: 0.0, max_h: f32::INFINITY }, font);
                        tallest = tallest.max(s.h + m.down());
                    } else {
                        let h = tallest - m.down();
                        if (c.rect.h - h).abs() > 0.01 {
                            self.run(c, cid, Limits::tight(w, h), font);
                        }
                        c.rect.x = pad.l + i as f32 * (cell + gap) + m.l;
                        c.rect.y = pad.t + y + m.t;
                    }
                }
            }
            y += tallest + if r + 1 < rows { gap } else { 0.0 };
        }
        Size { w: width, h: y }
    }

    fn scroll<S>(&mut self, el: &mut El<S>, id: u64, lim: Limits, font: Inherited) -> Size {
        let Some(c) = el.children.first_mut() else {
            return Size::default();
        };
        let m = c.margin;
        let cid = Self::child_id(c, id, 0);
        let view = |content: f32| content.max(lim.min_h).min(lim.max_h);
        // A page that fills the window, until there is less of that than it can do with.
        let fills = c.grow > 0.0 && c.min_h > 0.0 && lim.max_h.is_finite();
        let (min_h, max_h) = if fills { [c.min_h.max(lim.max_h - m.down()); 2].into() } else { (0.0, f32::INFINITY) };
        // Whether the bar is needed is known only afterwards; last time's answer is nearly
        // always still right, and saves laying the page out twice.
        let mut bar = self.memory.scroll(id).overflows;
        for _ in 0..2 {
            let w = (lim.max_w - m.across() - if bar { BAR } else { 0.0 }).max(0.0);
            let min_w = if lim.min_w >= lim.max_w { w } else { 0.0 };
            let s = self.run(c, cid, Limits { min_w, max_w: w, min_h, max_h }, font);
            el.content_h = s.h + m.down();
            let overflows = el.content_h > view(el.content_h) + 0.5;
            if overflows == bar {
                break;
            }
            bar = overflows;
        }
        c.rect.x = el.pad.l + m.l;
        c.rect.y = el.pad.t + m.t;
        let size = Size { w: c.rect.w + m.across() + if bar { BAR } else { 0.0 }, h: view(el.content_h) };
        self.memory.scroll(id).settle(el.content_h, size.h);
        size
    }

    fn list<S>(&mut self, el: &mut El<S>, id: u64, lim: Limits, font: Inherited) -> Size {
        let Kind::List { count, estimate, key, build } = &el.kind else {
            return Size::default();
        };
        let height = if lim.max_h.is_finite() { lim.max_h } else { 480.0 };
        let mut heights = std::mem::take(&mut self.memory.scroll(id).heights);
        let known =
            |heights: &std::collections::HashMap<u64, f32>, k: u64| heights.get(&k).copied().unwrap_or(*estimate);

        let keys: Vec<u64> = (0..*count).map(key).collect();
        let total: f32 = keys.iter().map(|k| known(&heights, *k)).sum();
        let bar = total > height + 0.5;
        let w = (lim.max_w - if bar { BAR } else { 0.0 }).max(0.0);
        let state = self.memory.scroll(id);
        state.settle(total, height);
        let wanted = state.reveal.take().and_then(|row| keys.iter().position(|k| *k == row));
        if let Some(i) = wanted {
            let y: f32 = keys[..i].iter().map(|k| known(&heights, *k)).sum();
            let last = y.min((total - height).max(0.0));
            state.offset = state.offset.clamp((y + known(&heights, keys[i]) - height).clamp(0.0, last), last);
            state.target = state.offset;
        }
        let top = state.offset;

        let mut rows = Vec::new();
        let mut y = 0.0;
        for (i, k) in keys.iter().enumerate() {
            let h = known(&heights, *k);
            // One screen's third on either side, so a flick of the wheel finds rows ready.
            if y + h >= top - height * 0.3 && y <= top + height * 1.3 {
                let mut r = build(i);
                let m = r.margin;
                let rid = mix(id, *k);
                let w = (w - m.across()).max(0.0);
                let s = self.run(&mut r, rid, Limits { min_w: w, max_w: w, min_h: 0.0, max_h: f32::INFINITY }, font);
                r.key = Some(rid);
                r.rect.x = el.pad.l + m.l;
                r.rect.y = el.pad.t + y + m.t;
                heights.insert(*k, s.h + m.down());
                y += s.h + m.down();
                rows.push(r);
            } else {
                y += h;
            }
        }
        if heights.len() > keys.len() * 2 + 64 {
            let keep: std::collections::HashSet<u64> = keys.iter().copied().collect();
            heights.retain(|k, _| keep.contains(k));
        }
        el.children = rows;
        el.content_h = y;
        let state = self.memory.scroll(id);
        state.heights = heights;
        state.settle(y, height);
        Size { w: lim.max_w, h: if lim.min_h >= lim.max_h { height } else { height.min(y) } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::el::*;
    use crate::geometry::Rect;

    fn place<'a>(mut el: El<'a, ()>, w: f32, h: f32) -> El<'a, ()> {
        let mut texts = Texts::new().unwrap();
        let mut memory = Memory::default();
        let font = Inherited { size: 15.0, weight: 400, mono: false };
        Layout { texts: &mut texts, memory: &mut memory }.run(&mut el, 1, Limits::tight(w, h), font);
        el
    }

    fn fixed<'a>(w: f32, h: f32) -> El<'a, ()> {
        stack().w(w).h(h)
    }

    #[test]
    fn a_row_gives_what_is_left_to_the_child_that_grows() {
        let r =
            place(row().gap(10.0).child(fixed(50.0, 20.0)).child(col().grow()).child(fixed(30.0, 40.0)), 300.0, 60.0);
        let x: Vec<_> = r.children.iter().map(|c| (c.rect.x, c.rect.w)).collect();
        assert_eq!(x, [(0.0, 50.0), (60.0, 200.0), (270.0, 30.0)]);
        assert_eq!(r.children[0].rect.y, 20.0);
    }

    #[test]
    fn what_a_growing_child_may_not_take_goes_to_the_others() {
        let r = |w: f32| {
            let r = row().gap(10.0).child(col().grow().max_w(100.0)).child(col().grow_by(2.0)).child(col().grow());
            place(r, w, 60.0).children.iter().map(|c| c.rect.w).collect::<Vec<_>>()
        };
        assert_eq!(r(420.0), [100.0, 200.0, 100.0]);
        assert_eq!(r(720.0), [100.0, 400.0, 200.0]);
    }

    #[test]
    fn a_column_stretches_and_a_loose_one_takes_its_widest_child() {
        let c = place(col().pad(10.0).child(fixed(50.0, 20.0)).child(row().child(fixed(80.0, 5.0))), 200.0, 100.0);
        assert_eq!(c.children[1].rect, Rect::new(10.0, 30.0, 180.0, 5.0));
        let r = place(row().child(col().child(fixed(50.0, 20.0)).child(row().h(4.0))), 200.0, 100.0);
        assert_eq!(r.children[0].rect.w, 50.0);
        assert_eq!(r.children[0].children[1].rect.w, 50.0);
    }

    #[test]
    fn grid_cells_share_the_width_and_the_tallest_height() {
        let g = place(grid(2).gap(10.0).child(fixed(1.0, 30.0)).child(col()).child(col()), 210.0, 100.0);
        assert_eq!(g.children[1].rect, Rect::new(110.0, 0.0, 100.0, 30.0));
        assert_eq!(g.children[2].rect.y, 40.0);
    }

    #[test]
    fn content_can_follow_the_width_it_gets() {
        let page =
            |w: f32| place(row().child(fit(|w| fixed(w / 2.0, if w < 100.0 { 5.0 } else { 9.0 })).grow()), w, 50.0);
        assert_eq!(page(80.0).children[0].children[0].rect, Rect::new(0.0, 0.0, 40.0, 5.0));
        assert_eq!(page(200.0).children[0].children[0].rect, Rect::new(0.0, 0.0, 100.0, 9.0));
    }

    #[test]
    fn wrap_starts_a_new_line_when_the_width_runs_out() {
        let g = place(wrap().gap(10.0).each((0..3).map(|_| fixed(60.0, 20.0))), 150.0, 100.0);
        let at: Vec<_> = g.children.iter().map(|c| (c.rect.x, c.rect.y)).collect();
        assert_eq!(at, [(0.0, 0.0), (70.0, 0.0), (0.0, 30.0)]);

        let line = |w: f32| {
            let g = place(wrap().gap(10.0).child(stack().h(20.0).grow().min_w(60.0)).child(fixed(80.0, 20.0)), w, 90.0);
            g.children.iter().map(|c| (c.rect.x, c.rect.y, c.rect.w)).collect::<Vec<_>>()
        };
        assert_eq!(line(200.0), [(0.0, 0.0, 110.0), (120.0, 0.0, 80.0)]);
        assert_eq!(line(140.0), [(0.0, 0.0, 140.0), (0.0, 30.0, 80.0)]);
    }

    #[test]
    fn a_list_builds_only_the_rows_on_screen() {
        let l = place(list("l", 10_000, 20.0, |i| i as u64, |_| fixed(10.0, 25.0)), 200.0, 200.0);
        assert!(l.children.len() < 20, "{}", l.children.len());
        assert!(l.content_h > 200_000.0);
    }

    #[test]
    fn a_list_moves_only_as_far_as_it_takes_to_see_a_row() {
        let mut texts = Texts::new().unwrap();
        let mut memory = Memory::default();
        let font = Inherited { size: 15.0, weight: 400, mono: false };
        for (row, offset) in [(3, 0.0), (50, 820.0), (45, 820.0), (30, 600.0), (99, 1800.0), (500, 1800.0)] {
            memory.scroll(1).reveal = Some(row);
            let mut l: El<()> = list("l", 100, 20.0, |i| i as u64, |_| fixed(10.0, 20.0));
            Layout { texts: &mut texts, memory: &mut memory }.run(&mut l, 1, Limits::tight(200.0, 200.0), font);
            assert_eq!(memory.scroll(1).offset, offset, "{row}");
        }
    }

    #[test]
    fn text_wraps_only_when_asked() {
        let long = "many words that cannot possibly fit on one line of this narrow box";
        let c = place(col().child(text(long)).child(text(long).wrapped()), 120.0, 400.0);
        assert!(c.children[1].rect.h > c.children[0].rect.h * 3.0);
    }

    #[test]
    fn a_dialog_is_as_tall_as_its_content_up_to_its_limit() {
        let dialog = |h: f32| {
            let body = col().max_h(150.0).child(fixed(10.0, 20.0)).child(scroll("s", fixed(10.0, h)).grow());
            place(stack().child(col().justify(Align::Center).align(Align::Center).child(body)), 300.0, 300.0)
        };
        assert_eq!(dialog(40.0).children[0].children[0].rect.h, 60.0);
        assert_eq!(dialog(900.0).children[0].children[0].rect.h, 150.0);
    }

    #[test]
    fn a_page_with_a_smallest_height_fills_its_scroll_area_or_scrolls() {
        let page = |h: f32| {
            let page = col().grow().min_h(100.0).child(fixed(10.0, 20.0)).child(col().grow());
            let s = place(scroll("s", page), 200.0, h);
            (s.content_h, s.children[0].children[1].rect.h)
        };
        assert_eq!(page(300.0), (300.0, 280.0));
        assert_eq!(page(60.0), (100.0, 80.0));
    }
}
