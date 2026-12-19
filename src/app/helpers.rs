//! Small drawing and text helpers.

use super::*;

pub(super) fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| "/".into())
}

pub(super) fn query_id(tab: u64) -> egui::Id {
    egui::Id::unique(("query", tab))
}

pub(super) fn kinds(programs: &Programs, t: &Tab) -> (Vec<PathBuf>, Vec<String>) {
    let files = t.selection();
    let folders: std::collections::HashSet<PathBuf> =
        t.view.iter().map(|&i| &t.entries[i]).filter(|e| e.is_dir && t.selected.contains(&e.rel)).map(|e| t.dir.join(&e.rel)).collect();
    let kinds = files.iter().map(|f| programs.type_of(&f.file_name().unwrap_or_default().to_string_lossy(), folders.contains(f))).collect();
    (files, kinds)
}

pub(super) fn set_theme(ctx: &egui::Context, name: &str) {
    ctx.set_theme(match name {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        // Plasma's colour scheme decides, whatever the rest of the system says.
        _ => match plasma::get() {
            Some(s) if s.dark => egui::ThemePreference::Dark,
            Some(_) => egui::ThemePreference::Light,
            None => egui::ThemePreference::System,
        },
    });
}

/// A centred dialog. `None` means it was dismissed with Escape or a click outside.
pub(super) fn modal<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    let m = egui::Modal::new(egui::Id::unique(("modal", id))).show(ctx, |ui| {
        ui.set_width(width.min(ctx.content_rect().width() - 60.0));
        ui.spacing_mut().item_spacing.y = 8.0;
        add(ui)
    });
    (!m.should_close()).then_some(m.inner)
}

pub(super) fn clipped(s: &str, size: f32, color: Color32, width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    job
}

/// Draws one line, cut off with "…" at `width`. Returns the width used.
pub(super) fn text(p: &egui::Painter, left_middle: Pos2, width: f32, s: &str, size: f32, color: Color32) -> f32 {
    let g = p.layout_job(clipped(s, size, color, width));
    let used = g.size().x;
    p.galley(left_middle - vec2(0.0, g.size().y / 2.0), g, color);
    used
}

/// An arrow pointing along `way`. The built-in fonts don't have matching ones.
pub(super) fn arrow(p: &egui::Painter, c: Pos2, way: egui::Vec2, color: Color32) {
    let (s, side) = (Stroke::new(1.5, color), way.rot90());
    let tip = c + way * 5.0;
    p.line_segment([c - way * 5.0, tip], s);
    p.line_segment([tip, tip - way * 4.0 + side * 4.0], s);
    p.line_segment([tip, tip - way * 4.0 - side * 4.0], s);
}

pub(super) fn folder_icon(p: &egui::Painter, c: Pos2, color: Color32, link: bool) {
    let r = Rect::from_center_size(c + vec2(0.0, 1.0), vec2(15.0, 10.5));
    p.rect_filled(Rect::from_min_size(r.min - vec2(0.0, 2.5), vec2(7.0, 5.0)), 1.5, color);
    p.rect_filled(r, 2.0, color);
    if link {
        link_mark(p, r, color);
    }
}

pub(super) fn file_icon(p: &egui::Painter, c: Pos2, color: Color32, link: bool) {
    let r = Rect::from_center_size(c, vec2(11.0, 14.0));
    let s = Stroke::new(1.2, color);
    let fold = 4.0;
    let points = vec![r.left_top(), r.right_top() - vec2(fold, 0.0), r.right_top() + vec2(0.0, fold), r.right_bottom(), r.left_bottom()];
    p.add(egui::Shape::closed_line(points, s));
    if link {
        link_mark(p, r, color);
    }
}

pub(super) fn folder_large(p: &egui::Painter, c: Pos2, side: f32, color: Color32) {
    let r = Rect::from_center_size(c + vec2(0.0, side * 0.05), vec2(side, side * 0.7));
    p.rect_filled(Rect::from_min_size(r.min - vec2(0.0, side * 0.12), vec2(side * 0.42, side * 0.3)), side * 0.06, color.gamma_multiply(0.75));
    p.rect_filled(r, side * 0.06, color);
}

/// A sheet of paper with the file's ending on it.
pub(super) fn file_large(p: &egui::Painter, c: Pos2, side: f32, color: Color32, ending: &str) {
    let r = Rect::from_center_size(c, vec2(side * 0.76, side));
    let (s, fold) = (Stroke::new((side / 40.0).clamp(1.2, 2.5), color), side * 0.24);
    let corner = r.right_top() + vec2(-fold, fold);
    p.add(egui::Shape::closed_line(vec![r.left_top(), corner - vec2(0.0, fold), corner + vec2(fold, 0.0), r.right_bottom(), r.left_bottom()], s));
    p.add(egui::Shape::line(vec![corner - vec2(0.0, fold), corner, corner + vec2(fold, 0.0)], s));
    if side > 34.0 && !ending.is_empty() && ending.chars().count() <= 5 {
        p.text(r.center() + vec2(0.0, side * 0.14), Align2::CENTER_CENTER, ending.to_uppercase(), FontId::proportional(side * 0.19), color);
    }
}

pub(super) fn link_mark(p: &egui::Painter, r: Rect, color: Color32) {
    p.circle(r.left_bottom() + vec2(1.0, -1.0), 3.2, color, Stroke::new(1.5, p.ctx().global_style().visuals.panel_fill));
}

pub(super) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(super) fn count(n: usize, what: &str) -> String {
    let end = match n {
        1 => "",
        _ if what.ends_with("ch") => "es",
        _ => "s",
    };
    format!("{} {what}{end}", thousands(n))
}

pub(super) fn lines(files: &[PathBuf]) -> String {
    files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n")
}

/// Quoted only if a shell would trip over it.
pub(super) fn quoted(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.chars().all(|c| c.is_alphanumeric() || "/._-+@%:,=".contains(c)) { s.into_owned() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!([quoted("/a/b.txt".as_ref()), quoted("/it's a".as_ref())], ["/a/b.txt", "'/it'\\''s a'"]);
    }

    #[test]
    fn counts_read_well() {
        assert_eq!([count(1, "item"), count(1234, "item"), count(2, "match")], ["1 item", "1,234 items", "2 matches"]);
    }
}
