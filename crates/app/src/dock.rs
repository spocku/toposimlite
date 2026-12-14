//! Side panels on screen: docked, floating inside the app, or as drawers on narrow windows.
use crate::layout::{self, Fit, Pane, Place};
use crate::theme::color;
use crate::App;
use eframe::egui::{self, Rect, RichText, Ui, Vec2};

impl App {
    /// Sets the interface zoom and decides where panels fit, before anything is drawn.
    pub(crate) fn fit_window(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        if (zoom - self.applied_zoom).abs() > 0.001 {
            // Ctrl + or Ctrl - changed it: that becomes the chosen size.
            self.layout.zoom = zoom.clamp(0.7, 1.6);
            self.applied_zoom = self.layout.zoom;
            self.save_settings();
        }
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        let base = ctx.content_rect().size() * ctx.pixels_per_point() / native;
        let want = if self.layout.zoom > 0.0 {
            self.layout.zoom
        } else {
            layout::auto_zoom([base.x, base.y])
        };
        if (want - zoom).abs() > 0.005 {
            ctx.set_zoom_factor(want);
        }
        self.applied_zoom = want;
        // Points at the zoom in use.
        let width = base.x / want;
        self.arrangement = layout::arrange(&self.layout, width);
        if let Some(p) = self.drawer {
            if self.arrangement.fit(p) != Some(Fit::Drawer) {
                self.drawer = None;
            }
        }
    }

    pub(crate) fn pane_visible(&self, p: Pane) -> bool {
        match self.arrangement.fit(p) {
            Some(Fit::Drawer) => self.drawer == Some(p),
            _ => self.layout.get(p).shown,
        }
    }

    /// The panel's menu entry and shortcut: a drawer opens or closes, anything else shows or
    /// hides.
    pub(crate) fn toggle_pane(&mut self, p: Pane) {
        if self.arrangement.fit(p) == Some(Fit::Drawer) {
            self.drawer = if self.drawer == Some(p) {
                None
            } else {
                Some(p)
            };
            return;
        }
        let s = self.layout.get_mut(p);
        s.shown = !s.shown;
        self.save_settings();
    }

    pub(crate) fn place_pane(&mut self, p: Pane, place: Place) {
        let s = self.layout.get_mut(p);
        s.place = place;
        s.shown = true;
        if self.drawer == Some(p) {
            self.drawer = None;
        }
        self.save_settings();
    }

    /// One panel inside `rect`: its card, a header to move it, and its contents.
    pub(crate) fn pane_card(&mut self, ui: &mut Ui, pane: Pane, rect: Rect) {
        let docked = matches!(self.arrangement.fit(pane), Some(Fit::Docked(_)));
        if !docked {
            // Over the view, a see-through card would mix with the picture behind it.
            let r = egui::CornerRadius::same(self.theme().radius);
            let back = color(&self.theme().background);
            ui.painter().rect_filled(rect.shrink(5.0), r, back);
        }
        self.theme().paint_card(ui.painter(), rect.shrink(5.0));
        let inner = rect.shrink2(Vec2::new(17.0, 12.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            self.pane_header(ui, pane);
            egui::ScrollArea::vertical()
                .id_salt(pane.title())
                .auto_shrink(false)
                .show(ui, |ui| match pane {
                    Pane::Steps => self.left(ui),
                    Pane::Results => self.right(ui),
                });
        });
    }

    fn pane_header(&mut self, ui: &mut Ui, pane: Pane) {
        let place = self.layout.get(pane).place;
        let drawer = self.arrangement.fit(pane) == Some(Fit::Drawer);
        ui.horizontal(|ui| {
            let t = self.theme();
            // The title gives way to the buttons on a narrow panel.
            if ui.available_width() > 400.0 || drawer {
                ui.label(
                    RichText::new(pane.title())
                        .color(color(&t.text_dim))
                        .small(),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hide = if drawer { "Close" } else { "Hide" };
                // Same size as the place buttons beside it.
                if ui
                    .add(egui::Button::new(RichText::new(hide).small()))
                    .on_hover_text("Hide this panel (View menu brings it back)")
                    .clicked()
                {
                    self.toggle_pane(pane);
                }
                // A drawer only closes; it docks again when the window is wide enough.
                let places: &[(Place, &str, &str)] = if drawer {
                    &[]
                } else {
                    &[
                        (
                            Place::Window,
                            "Window",
                            "Open this panel in its own window, which can go to another screen; closing it docks the panel again",
                        ),
                        (
                            Place::Float,
                            "Float",
                            "Float this panel as a window you can move and resize",
                        ),
                        (Place::Right, "Right", "Dock this panel on the right"),
                        (Place::Left, "Left", "Dock this panel on the left"),
                    ]
                };
                // A narrow panel puts its places in a menu, so the row never overflows.
                if ui.available_width() < 300.0 && !places.is_empty() {
                    ui.menu_button(RichText::new("Place").small(), |ui| {
                        for &(to, name, hint) in places.iter().rev() {
                            let on = place == to;
                            if ui.selectable_label(on, name).on_hover_text(hint).clicked() && !on {
                                self.place_pane(pane, to);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text("Dock this panel left or right, float it, or give it its own window");
                    return;
                }
                for &(to, name, hint) in places {
                    let on = place == to;
                    if ui
                        .add(egui::Button::selectable(on, RichText::new(name).small()))
                        .on_hover_text(hint)
                        .clicked()
                        && !on
                    {
                        self.place_pane(pane, to);
                    }
                }
            });
        });
        ui.add_space(2.0);
    }

    /// Floating panels: windows inside the app that move, resize, and dock again when dropped
    /// at an edge.
    pub(crate) fn floating(&mut self, ctx: &egui::Context) {
        let area = self.work;
        let a = [area.left(), area.top(), area.width(), area.height()];
        for pane in Pane::BOTH {
            let s = *self.layout.get(pane);
            if !s.shown || s.place != Place::Float {
                continue;
            }
            let f = layout::clamp_float(s.float, a);
            let start = Rect::from_min_size(egui::pos2(f[0], f[1]), Vec2::new(f[2], f[3]));
            let r = egui::Window::new(pane.title())
                .id(egui::Id::unique(("float", pane.title())))
                .title_bar(false)
                .frame(egui::Frame::NONE)
                .resizable(true)
                .movable(true)
                .default_rect(start)
                .min_size(Vec2::new(220.0, 160.0))
                .constrain_to(area)
                .show(ctx, |ui| {
                    let rect = ui.max_rect().expand2(Vec2::new(0.0, 0.0));
                    ui.set_min_size(rect.size());
                    self.pane_card(ui, pane, rect);
                });
            let Some(r) = r else { continue };
            let now = r.response.rect;
            let moved = [now.left(), now.top(), now.width(), now.height()];
            let released = ctx.input(|i| i.pointer.any_released());
            if moved != s.float {
                self.layout.get_mut(pane).float = moved;
                if released {
                    if let Some(side) = layout::snap(moved, a) {
                        self.place_pane(pane, side);
                    } else {
                        self.save_settings();
                    }
                }
            }
        }
    }

    /// On narrow windows, a docked panel that does not fit slides over the view when opened.
    pub(crate) fn show_drawer(&mut self, ctx: &egui::Context) {
        let Some(pane) = self.drawer else { return };
        let area = self.work;
        let s = *self.layout.get(pane);
        let w = s.width.min(area.width() * 0.92);
        let x = if s.place == Place::Right {
            area.right() - w
        } else {
            area.left()
        };
        let rect = Rect::from_min_size(egui::pos2(x, area.top()), Vec2::new(w, area.height()));
        egui::Area::new(egui::Id::unique(("drawer", pane.title())))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                self.pane_card(ui, pane, rect);
            });
        // A click outside the drawer (but below the top bar) closes it.
        let outside = ctx.input(|i| {
            i.pointer.any_click()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && area.contains(p))
        });
        if outside {
            self.drawer = None;
        }
    }

    /// Panels in their own system windows. Closing one docks the panel back on its side.
    pub(crate) fn system_windows(&mut self, ctx: &egui::Context) {
        for pane in Pane::BOTH {
            let s = *self.layout.get(pane);
            if !s.shown || s.place != Place::Window {
                continue;
            }
            let id = egui::ViewportId::from_hash_of(("pane window", pane.title()));
            let mut b = egui::ViewportBuilder::default()
                .with_title(format!("toposimlite - {}", pane.title()))
                .with_inner_size([s.window[2], s.window[3]])
                .with_min_inner_size([260.0, 240.0]);
            let pos = if s.window[0].is_finite() {
                Some(egui::pos2(s.window[0], s.window[1]))
            } else {
                // First time: beside the main window's own corner, on the same screen.
                ctx.input(|i| i.viewport().outer_rect)
                    .map(|r| r.min + Vec2::new(40.0, 90.0))
            };
            if let Some(p) = pos {
                b = b.with_position(p);
            }
            if self.scripted {
                // Walk-throughs never take the keyboard away from whoever is at the computer.
                b = b.with_active(false).with_always_on_top();
            }
            let (close, outer, inner) = ctx.show_viewport_immediate(id, b, |ui, class| {
                let rect = ui.max_rect();
                if class != egui::ViewportClass::EmbeddedWindow {
                    let back = color(&self.theme().background);
                    ui.painter().rect_filled(rect, 0.0, back);
                }
                self.pane_card(ui, pane, rect);
                ui.ctx().input(|i| {
                    (
                        i.viewport().close_requested(),
                        i.viewport().outer_rect,
                        i.viewport().inner_rect,
                    )
                })
            });
            if close {
                let side = if pane == Pane::Steps {
                    Place::Left
                } else {
                    Place::Right
                };
                self.place_pane(pane, side);
                continue;
            }
            if let (Some(o), Some(i)) = (outer, inner) {
                let w = [o.min.x, o.min.y, i.width(), i.height()];
                if w != self.layout.get(pane).window {
                    self.layout.get_mut(pane).window = w;
                    let settled = !ctx.input(|i| i.pointer.any_down());
                    if settled {
                        self.save_settings();
                    }
                }
            }
        }
    }
}
