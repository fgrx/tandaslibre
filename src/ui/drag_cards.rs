use super::{App, MUSIC_TAB_ICON, TANDAS_TAB_ICON};
use crate::appearance::Role;
use rune::{col, el, icon, row, text, Anim, Color, El, TextStyle};

pub(crate) enum Hand<'a> {
    Tanda(usize, Vec<&'a str>),
    Tracks(usize),
}

pub(crate) fn preview(
    app: &App,
    [width, height]: [f32; 2],
    [x, y]: [f32; 2],
    hand: Hand<'_>,
    color: Option<Color>,
    title: &str,
    subtitle: &str,
) -> El {
    let lang = app.language();
    let (key, glyph, count, lines) = match &hand {
        Hand::Tanda(n, tracks) => ("tanda-drag-preview", &TANDAS_TAB_ICON, *n, tracks.as_slice()),
        Hand::Tracks(n) => ("track-drag-preview", &MUSIC_TAB_ICON, *n, &[][..]),
    };
    let fan = matches!(hand, Hand::Tracks(2..));
    let visible = lines.len().min(4);
    let padding = if fan { 18.0 } else { 5.0 };
    let card_w = if lines.is_empty() { 194.0_f32 } else { 244.0 };
    let card_w = card_w.min((width - 2.0 * padding - 16.0).max(1.0));
    let card_h = 64.0 + visible as f32 * 19.0;
    let w = card_w + padding * 2.0;
    let h = card_h + padding * 2.0;
    // Slide along the nearest edge without jumping across the pointer.
    let left = (x + 14.0).min(width - w - 8.0).max(8.0);
    let top = if y + 14.0 + h <= height || left > x {
        (y + 14.0).min(height - h - 8.0)
    } else {
        y - h - 14.0
    }.max(8.0);
    let kit = color.map_or_else(|| app.panel_kit(Role::Cards), |c| app.surface_kit(c));
    let paper = color.unwrap_or(kit.c.layer_01);
    let ink = kit.c.text_base;
    let accent = kit.c.text_accent;
    let mut hand = el().key(key)
        .pin(Some(left), Some(top), None, None)
        .size(w, h)
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .instant_changes()
        .inert()
        .a11y_hidden();
    // Keep the footprint independent of the number of selected tracks.
    if fan {
        for (key, dx, angle, fill) in [
            ("drag-card-left", -9.0, -0.15, app.kit.c.layer_03),
            ("drag-card-right", 9.0, 0.13, app.kit.c.layer_02),
        ] {
            hand = hand.child(el().key(key)
                .absolute(padding + dx, padding - 5.0)
                .size(card_w, card_h).radius(8.0)
                .fill(fill).border(1.0, app.kit.c.text_base.alpha(0.35))
                .shadow(3.0, 6.0, Color::BLACK.alpha(0.2))
                .rotate(angle));
        }
    }
    let count_label = if count == 1 {
        lang.tr("1 track", "1 morceau", "1 tema").to_owned()
    } else {
        format!("{count} {}", lang.tr("tracks", "morceaux", "temas"))
    };
    let front = col().key("drag-card-front")
        .absolute(padding, padding)
        .size(card_w, card_h).radius(8.0)
        .fill(paper).border(1.0, accent)
        .shadow(6.0, 14.0, Color::BLACK.alpha(0.26))
        .rotate(if fan { -0.025 } else { -0.045 })
        .px(11.0).py(8.0)
        .child(row().w_full().h(21.0).center_y().gap(6.0)
            .child(icon(glyph, 16.0).color(accent))
            .child(text(title).font(TextStyle::new(15.0, 670.0))
                .color(ink).grow(1.0).min_w(0.0).shrink().truncate()))
        .child(row().w_full().h(22.0).center_y().gap(6.0)
            .child(text(subtitle).font(TextStyle::new(12.0, 500.0))
                .color(kit.c.text_muted).grow(1.0).min_w(0.0).shrink().truncate())
            .children((count > 1 || visible > 0).then(|| {
                text(count_label).key("drag-card-count").font(TextStyle::new(12.0, 650.0)).color(accent)
            })))
        .children(lines.iter().take(visible).enumerate().map(|(index, title)| {
            row().w_full().h(19.0).center_y().gap(5.0)
                .child(text((index + 1).to_string()).w(14.0)
                    .font(TextStyle::new(12.0, 600.0)).color(accent))
                .child(text(*title).font(TextStyle::new(13.0, 500.0))
                    .color(ink).grow(1.0).min_w(0.0).shrink().truncate())
        }));
    hand.child(front)
}
