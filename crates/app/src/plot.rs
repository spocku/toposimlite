//! Small line plots drawn with the theme's colours.
use crate::theme::{color, Theme};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Ui, Vec2};
use topo_core::Units;
use topo_tests::Curve;

/// Round tick spacing for a span, about five ticks.
#[cfg(test)]
fn step(span: f64) -> f64 {
    step_n(span, 5.0)
}

/// Round tick spacing for a span, about `n` ticks.
fn step_n(span: f64, n: f64) -> f64 {
    let raw = span / n;
    let p = 10f64.powf(raw.log10().floor());
    let m = raw / p;
    p * if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    }
}

fn short(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".into()
    } else if !(1e-3..1e5).contains(&a) {
        // One decimal, so 1.5e6 and 2e6 stay apart; a bare ".0" is dropped.
        format!("{v:.1e}").replace(".0e", "e")
    } else if a >= 100.0 {
        format!("{v:.0}")
    } else if a >= 1.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

/// A plot with a line across it at `cursor` along x (SI), such as the moment played back.
pub fn plot_at(ui: &mut Ui, c: &Curve, units: Units, t: &Theme, size: Vec2, cursor: Option<f64>) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter_at(rect);
    let font = FontId::proportional(t.text_size * 0.85);
    let (ink, dim) = (color(&t.text), color(&t.text_dim));
    p.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, dim.gamma_multiply(0.5)),
        egui::StrokeKind::Inside,
    );
    let (ux, kx) = units.unit(c.x.quantity);
    let (uy, ky) = units.unit(c.y.quantity);
    let map = |v: f64, k: f64, log: bool| {
        let v = v / k;
        if log {
            v.max(1e-300).log10()
        } else {
            v
        }
    };
    let pts: Vec<Vec<[f64; 2]>> = c
        .lines
        .iter()
        .map(|(_, l)| {
            l.iter()
                .filter(|q| q[0].is_finite() && q[1].is_finite())
                .filter(|q| (!c.log[0] || q[0] > 0.0) && (!c.log[1] || q[1] > 0.0))
                .map(|q| [map(q[0], kx, c.log[0]), map(q[1], ky, c.log[1])])
                .collect()
        })
        .collect();
    let marks: Vec<(String, [f64; 2])> = c
        .marks
        .iter()
        .filter(|(_, q)| q[0].is_finite() && q[1].is_finite())
        .map(|(n, q)| {
            (
                n.clone(),
                [map(q[0], kx, c.log[0]), map(q[1], ky, c.log[1])],
            )
        })
        .collect();
    let all = pts.iter().flatten().chain(marks.iter().map(|m| &m.1));
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in all {
        for a in 0..2 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
    }
    let title = c.title.to_string();
    p.text(
        rect.left_top() + Vec2::new(6.0, 4.0),
        Align2::LEFT_TOP,
        title,
        font.clone(),
        ink,
    );
    if !lo[0].is_finite() {
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Waiting for the first points...",
            font.clone(),
            dim,
        );
        return;
    }
    for a in 0..2 {
        if !c.log[a] {
            lo[a] = lo[a].min(0.0);
        }
        if hi[a] - lo[a] <= 1e-300 {
            hi[a] = lo[a] + 1.0;
        }
        let pad = 0.05 * (hi[a] - lo[a]);
        hi[a] += pad;
    }
    let area = Rect::from_min_max(
        rect.left_top() + Vec2::new(54.0, 42.0),
        rect.right_bottom() - Vec2::new(12.0, 34.0),
    );
    let to = |q: [f64; 2]| {
        Pos2::new(
            area.left() + ((q[0] - lo[0]) / (hi[0] - lo[0])) as f32 * area.width(),
            area.bottom() - ((q[1] - lo[1]) / (hi[1] - lo[1])) as f32 * area.height(),
        )
    };
    let grid = Stroke::new(1.0, dim.gamma_multiply(0.25));
    for a in 0..2 {
        // A narrow plot gets fewer ticks along x, so their labels never run together.
        let room = if a == 0 {
            (area.width() / 64.0).clamp(2.0, 5.0) as f64
        } else {
            (area.height() / 26.0).clamp(2.0, 5.0) as f64
        };
        let s = if c.log[a] {
            1.0
        } else {
            step_n(hi[a] - lo[a], room)
        };
        let mut v = (lo[a] / s).ceil() * s;
        while v <= hi[a] + 1e-9 * s {
            let label = if c.log[a] {
                format!("1e{v:.0}")
            } else {
                short(v)
            };
            if a == 0 {
                let x = to([v, lo[1]]).x;
                p.line_segment(
                    [Pos2::new(x, area.top()), Pos2::new(x, area.bottom())],
                    grid,
                );
                p.text(
                    Pos2::new(x, area.bottom() + 3.0),
                    Align2::CENTER_TOP,
                    label,
                    font.clone(),
                    dim,
                );
            } else {
                let y = to([lo[0], v]).y;
                p.line_segment(
                    [Pos2::new(area.left(), y), Pos2::new(area.right(), y)],
                    grid,
                );
                p.text(
                    Pos2::new(area.left() - 4.0, y),
                    Align2::RIGHT_CENTER,
                    label,
                    font.clone(),
                    dim,
                );
            }
            v += s;
        }
    }
    let axis = |name: &str, unit: &str| {
        if unit.is_empty() {
            name.to_owned()
        } else {
            format!("{name} ({unit})")
        }
    };
    p.text(
        Pos2::new(area.center().x, rect.bottom() - 2.0),
        Align2::CENTER_BOTTOM,
        axis(&c.x.label, ux),
        font.clone(),
        dim,
    );
    // Under the title rather than beside it, so the two never run into each other.
    p.text(
        Pos2::new(rect.left() + 6.0, rect.top() + 22.0),
        Align2::LEFT_TOP,
        axis(&c.y.label, uy),
        font.clone(),
        dim,
    );
    let colours: Vec<Color32> = [
        t.ramp[3].as_str(),
        t.info.as_str(),
        t.ramp[1].as_str(),
        t.warning.as_str(),
    ]
    .iter()
    .map(|c| color(c))
    .collect();
    for (i, line) in pts.iter().enumerate() {
        let c32 = colours[i % colours.len()];
        let path: Vec<Pos2> = line.iter().map(|q| to(*q)).collect();
        p.add(egui::Shape::line(path, Stroke::new(2.0, c32)));
        let y = area.top() + 4.0 + 15.0 * i as f32;
        p.line_segment(
            [
                Pos2::new(area.left() + 8.0, y + 6.0),
                Pos2::new(area.left() + 24.0, y + 6.0),
            ],
            Stroke::new(2.0, c32),
        );
        p.text(
            Pos2::new(area.left() + 28.0, y),
            Align2::LEFT_TOP,
            &c.lines[i].0,
            font.clone(),
            ink,
        );
    }
    if let Some(x) = cursor.filter(|_| !c.log[0]) {
        let x = to([x / kx, lo[1]]).x;
        if (area.left()..=area.right()).contains(&x) {
            p.line_segment(
                [Pos2::new(x, area.top()), Pos2::new(x, area.bottom())],
                Stroke::new(1.5, color(&t.accent)),
            );
        }
    }
    for (name, q) in &marks {
        let at = to(*q);
        p.circle_stroke(at, 4.0, Stroke::new(1.5, color(&t.danger)));
        // Near the right edge the label goes on the left of its mark.
        let left = at.x > area.right() - 70.0;
        p.text(
            at + Vec2::new(if left { -6.0 } else { 6.0 }, -6.0),
            if left {
                Align2::RIGHT_BOTTOM
            } else {
                Align2::LEFT_BOTTOM
            },
            name,
            font.clone(),
            ink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round() {
        assert_eq!(step(10.0), 2.0);
        assert_eq!(step(0.37), 0.05);
        assert_eq!(step(1234.0), 200.0);
        assert_eq!(step_n(2.5, 2.5), 1.0);
        assert_eq!(short(0.25), "0.250");
        assert_eq!(short(250.0), "250");
        assert_eq!(short(1.5e6), "1.5e6");
        assert_eq!(short(2e6), "2e6");
        assert_eq!(short(2.5e6), "2.5e6");
    }
}
