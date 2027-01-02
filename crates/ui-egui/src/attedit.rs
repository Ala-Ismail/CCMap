//! The Attribute Editor dialog: ATTEDIT / EATTEDIT typed or started
//! from a menu while one block reference with attributes is selected. It lists each attribute's
//! tag, prompt, value and appearance. Apply and OK send the changed fields to ATTEDIT (one
//! undo step each). With nothing suitable selected ATTEDIT asks at the command line instead, and
//! JSON calls never open the dialog.

use cadcraft_engine::doc::{Drawing, EntityKind, Handle};
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row as UiRow;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::vec2;
use serde_json::{Map, Value, json};

use crate::CadApp;
use crate::palettes::{pick_menu_keyed, prop_row};
use cadcraft_engine::doc::color::Color;

/// One attribute row: what the drawing had when the dialog opened, and what is typed now.
#[derive(Clone, Debug)]
pub struct Row {
    pub tag: String,
    pub prompt: String,
    pub value: String,
    pub editable: bool,
    pub invisible: bool,
    pub multiline: bool,
    /// The whole attribute the row was loaded from (see `cadcraft_engine::AttributeRow`): a row
    /// index is only the attribute's place in the reference, and a reorder of the block's
    /// definitions moves a different attribute — the same tag, value and insertion point is not
    /// enough to tell them apart.
    pub record: cadcraft_engine::doc::Attrib,
    pub typed: String,
}

impl Row {
    /// Whether `a` is still the attribute this row was loaded from: the whole stored attribute must
    /// be equal, including properties such as justification and alignment.
    fn is(&self, a: &cadcraft_engine::AttributeRow) -> bool {
        self.record == a.record
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Attribute,
    Text,
    Properties,
}

#[derive(Clone, PartialEq)]
struct Fields {
    layer: String,
    color: Color,
    style: String,
    height: String,
    degrees: String,
}

impl Fields {
    fn read(d: &Drawing, h: Handle, index: usize, a: &cadcraft_engine::doc::Attrib) -> Self {
        let (layer, color) = cadcraft_engine::attribute_properties(d, h, index).unwrap_or_else(|| ("0".into(), Color::ByLayer));
        let (style, height, rotation) = if let Some(m) = &a.multiline {
            (&m.mtext.style, m.mtext.height, m.mtext.rotation)
        } else {
            (&a.text.style, a.text.height, a.text.rotation)
        };
        Self { layer, color, style: style.clone(), height: height.to_string(), degrees: rotation.to_degrees().to_string() }
    }

    // Send only intentional changes. In particular, displaying an inherited
    // layer must never pin the attribute to that layer on a value-only edit.
    fn changes(&self, old: &Self) -> Value {
        let mut out = json!({});
        if old.layer != self.layer {
            out["layer"] = json!(self.layer);
        }
        if old.color != self.color {
            out["color"] = json!(self.color.name());
        }
        if old.style != self.style {
            out["style"] = json!(self.style);
        }
        for (key, original, input) in [("height", &old.height, &self.height), ("rotation", &old.degrees, &self.degrees)] {
            if original != input {
                // Preserve invalid input for command validation and feedback.
                out[key] = input.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map_or_else(|| json!(input), |v| json!(v));
            }
        }
        out
    }

    fn properties(&mut self, ui: &mut egui::Ui, d: &Drawing, h: Handle) {
        prop_row(ui, "Layer", |ui| {
            if let Some(layer) =
                pick_menu_keyed(ui, ui.scope_id().with("attribute-layer"), "Layer", &self.layer, d.layers.iter().map(|l| l.name.clone()))
            {
                self.layer = layer;
            }
        });
        prop_row(ui, "Color", |ui| {
            let layer_color = |name: &str| d.layer(name).map_or(Color::WHITE, |l| l.color);
            let block = d.entity(h).map_or(Color::WHITE, |e| Color::True(e.common.color.resolve(layer_color(&e.common.layer), Color::WHITE)));
            let rgb = self.color.resolve(layer_color(&self.layer), block);
            let id = ui.scope_id().with("attribute-color");
            let width = (ui.available_width() - 10.0).clamp(50.0, 260.0);
            if let Some(color) = crate::layers::color_button_resolved(ui, id, self.color, rgb, &self.color.name(), true, width) {
                self.color = color;
            }
        });
    }

    fn text_options(&mut self, ui: &mut egui::Ui, d: &Drawing) {
        prop_row(ui, "Text Style", |ui| {
            if let Some(style) =
                pick_menu_keyed(ui, ui.scope_id().with("attribute-style"), "Text Style", &self.style, d.text_styles.iter().map(|s| s.name.clone()))
            {
                self.style = style;
            }
        });
        for (label, text) in [("Height", &mut self.height), ("Rotation (degrees)", &mut self.degrees)] {
            prop_row(ui, label, |ui| {
                ui.add(egui::TextEdit::singleline(text).desired_width((ui.available_width() - 10.0).clamp(40.0, 160.0)));
            });
        }
    }
}

#[derive(Clone)]
struct Draft {
    original: Fields,
    fields: Fields,
}

impl Draft {
    fn new(original: Fields) -> Self {
        Self { fields: original.clone(), original }
    }
    fn dirty(&self) -> bool {
        self.fields != self.original
    }
}

// Keep a palette edit tied to the complete attribute, including repeated tags.
#[derive(Clone)]
struct Pending {
    record: cadcraft_engine::doc::Attrib,
    draft: Draft,
}

pub(crate) fn palette_fields(
    ui: &mut egui::Ui,
    d: &Drawing,
    h: Handle,
    index: usize,
    a: &cadcraft_engine::AttributeRow,
    stale: &mut bool,
) -> Option<Value> {
    let id = ui.scope_id().with("attribute-fields");
    let current = Fields::read(d, h, index, &a.record);
    let mut pending = ui
        .data_mut(|data| data.remove_temp::<Option<Pending>>(id).flatten())
        .unwrap_or_else(|| Pending { record: a.record.clone(), draft: Draft::new(current.clone()) });
    if pending.record != a.record || pending.draft.original != current {
        *stale |= pending.draft.dirty();
        return None;
    }
    let draft = &mut pending.draft;
    draft.fields.properties(ui, d, h);
    draft.fields.text_options(ui, d);
    let mut result = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(draft.dirty(), egui::Button::new(crate::tl!("Apply"))).clicked() {
            result = Some(draft.fields.changes(&draft.original));
        }
        if ui.add_enabled(draft.dirty(), egui::Button::new(crate::tl!("Reset"))).clicked() {
            draft.fields.clone_from(&draft.original);
        }
    });
    if result.is_none() {
        ui.data_mut(|data| data.insert_temp(id, Some(pending)));
    }
    result
}

/// The dialog's state while it is open.
#[derive(Default)]
pub struct State {
    tab: Tab,
    drafts: Vec<Draft>,
    /// The block reference edited.
    pub handle: Option<Handle>,
    /// The drawing it is in (`DocState::uid`): handles repeat across drawings, and the dialog
    /// doesn't stop another drawing's tab from being chosen.
    pub doc: Option<u64>,
    /// Its block's name (the dynamic block's for a dynamic block reference).
    pub block: String,
    pub rows: Vec<Row>,
    /// The row that is current: shown in bold, and its value box takes the focus when the
    /// dialog opens (the attribute double-clicked).
    pub current: Option<usize>,
    /// The current row's value box still has to take the focus.
    pub focus: bool,
    /// Why the last Apply failed.
    pub error: Option<String>,
}

/// The block reference the dialog edits: the selection as the active viewport shows it when that
/// is exactly one block reference with an attribute that can be changed.
fn selected_reference(app: &CadApp) -> Option<Handle> {
    let selection = app.session.selection();
    let [h] = selection.as_slice() else { return None };
    let st = app.session.state().ok()?;
    matches!(st.doc.entity(*h).map(|e| &e.kind), Some(EntityKind::Insert(_))).then_some(*h)?;
    cadcraft_engine::attributes(&st.doc, *h).iter().any(|a| a.editable).then_some(*h)
}

/// The name shown for block reference `h`: its dynamic block's, not its anonymous copy's.
fn block_name(d: &Drawing, h: Handle) -> String {
    if let Some(r) = cadcraft_engine::doc::dynblock::reference(d, h) {
        return r.definition;
    }
    match d.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Insert(i)) => i.block.clone(),
        _ => String::new(),
    }
}

/// Load the rows of block reference `h`.
fn load(app: &mut CadApp, h: Handle) {
    let Ok(st) = app.session.state() else { return };
    let rows: Vec<Row> = cadcraft_engine::attributes(&st.doc, h)
        .into_iter()
        .map(|a| Row {
            typed: a.value.clone(),
            tag: a.tag,
            prompt: a.prompt,
            value: a.value,
            editable: a.editable,
            invisible: a.invisible,
            multiline: a.multiline,
            record: a.record,
        })
        .collect();
    let current = app.attedit.current.filter(|i| rows.get(*i).is_some_and(|r| r.editable)).or_else(|| rows.iter().position(|r| r.editable));
    let drafts = rows.iter().enumerate().map(|(i, r)| Draft::new(Fields::read(&st.doc, h, i, &r.record))).collect();
    app.attedit = State {
        tab: app.attedit.tab,
        drafts,
        handle: Some(h),
        doc: Some(st.uid),
        block: block_name(&st.doc, h),
        rows,
        current,
        focus: false,
        error: None,
    };
}

/// Open the dialog on block reference `h` of the active drawing, with attribute `current` (an
/// index into its attributes, in `cadcraft_engine::attributes` order) current; without one, or
/// when that attribute can't be changed, the first one that can. False, and nothing opens, when
/// `h` is not a block reference with an attribute that can be changed.
pub fn open(app: &mut CadApp, h: Handle, current: Option<usize>) -> bool {
    let Ok(st) = app.session.state() else { return false };
    if !matches!(st.doc.entity(h).map(|e| &e.kind), Some(EntityKind::Insert(_))) {
        return false;
    }
    let attribs = cadcraft_engine::attributes(&st.doc, h);
    let Some(first) = attribs.iter().position(|a| a.editable) else { return false };
    let current = current.filter(|i| attribs.get(*i).is_some_and(|a| a.editable)).unwrap_or(first);
    app.attedit.tab = Tab::Attribute;
    app.attedit.current = Some(current);
    load(app, h);
    app.attedit.focus = true;
    app.ui.dialog = Some("attedit".into());
    true
}

/// The block reference the dialog edits, while the drawing it was opened for is the active one
/// and still has it.
fn edited(app: &CadApp) -> Option<Handle> {
    let h = app.attedit.handle?;
    let st = app.session.state().ok()?;
    (Some(st.uid) == app.attedit.doc && st.doc.entity(h).is_some()).then_some(h)
}

/// ATTEDIT / EATTEDIT opens the dialog when one editable reference is selected.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "attedit" | "ate" | "eattedit") || !params.is_null() {
        return None;
    }
    let h = selected_reference(app)?;
    if app.session.prompting() {
        app.session.cancel();
    }
    if app.session.prompting() {
        app.session.echo(crate::tl!("ATTEDIT: another command is still active."));
        return Some(Err("another command is still active".into()));
    }
    app.session.echo(format!("Command: {}", id.to_ascii_uppercase()));
    open(app, h, None).then_some(Ok(Value::Null))
}

/// The values typed that differ from the drawing's, as `attedit`'s `at` (by row, so attributes
/// sharing a tag stay apart).
fn changed(rows: &[Row]) -> Map<String, Value> {
    rows.iter().enumerate().filter(|(_, r)| r.editable && r.typed != r.value).map(|(i, r)| (i.to_string(), Value::String(r.typed.clone()))).collect()
}

/// True while the reference's attributes are still the ones the dialog listed: every stored
/// property of every row's attribute, its place included (two attributes can share a tag and a
/// value, and a reorder of the block's definitions swaps those).
fn rows_unchanged(app: &CadApp, h: Handle) -> bool {
    let Ok(st) = app.session.state() else { return false };
    let now = cadcraft_engine::attributes(&st.doc, h);
    now.len() == app.attedit.rows.len()
        && now
            .iter()
            .zip(&app.attedit.rows)
            .zip(&app.attedit.drafts)
            .enumerate()
            .all(|(i, ((a, r), draft))| r.is(a) && (!draft.dirty() || Fields::read(&st.doc, h, i, &a.record) == draft.original))
}

/// Apply: run `attedit` with the changed values; true when it went through (or nothing changed).
pub fn apply(app: &mut CadApp) -> bool {
    let Some(h) = edited(app) else { return false };
    let values = changed(&app.attedit.rows);
    let properties: Map<String, Value> =
        app.attedit.drafts.iter().enumerate().filter(|(_, d)| d.dirty()).map(|(i, d)| (i.to_string(), d.fields.changes(&d.original))).collect();
    if values.is_empty() && properties.is_empty() {
        return true;
    }
    if !rows_unchanged(app, h) {
        // Another command reordered, renamed or edited the attributes while the dialog was open:
        // a row index would address a different attribute now. Show what the drawing has, and say
        // in the dialog and on the command line why nothing was written.
        load(app, h);
        let msg = crate::tl!("The attributes changed while this dialog was open. Review them and apply again.").to_string();
        app.session.echo(msg.clone());
        app.attedit.error = Some(msg);
        return false;
    }
    match app.run("attedit", json!({ "handle": h.hex(), "at": values,"properties":properties })) {
        Ok(_) => {
            load(app, h);
            true
        }
        Err(e) => {
            app.attedit.error = Some(e);
            false
        }
    }
}

pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    // The reference went away (undo, erase from the command line) or another drawing is active:
    // nothing to edit.
    let (Some(h), Ok(d)) = (edited(app), app.session.doc()) else {
        *open = false;
        return;
    };
    let mut choice: Option<&str> = None;
    let st = &mut app.attedit;
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("Attribute Editor"),
        Dialog::new(crate::tl!("Attribute Editor"))
            .least_width(craft::ui::contract::LeastWidth::Points(446))
            .opened(Bind::bound(open))
            .resizable(true),
        |ui| {
            ui.set_min_width(460.0_f32.min(ui.available_width()));
            UiRow::new().show(ui, |ui, _| {
                Text::new(crate::tl!("Block:")).shade(Shade::Muted).show(ui);
                Text::new(st.block.to_string()).show(ui);
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut st.tab, Tab::Attribute, crate::tl!("Attribute"));
                ui.selectable_value(&mut st.tab, Tab::Text, crate::tl!("Text Options"));
                ui.selectable_value(&mut st.tab, Tab::Properties, crate::tl!("Properties"));
            });
            ui.separator();
            if st.tab != Tab::Attribute {
                let name = |i: usize, r: &Row| format!("{}. {}", i + 1, r.tag);
                if let Some(i) = st.current
                    && let Some(r) = st.rows.get(i)
                {
                    egui::ComboBox::from_label(crate::tl!("Current attribute")).selected_text(name(i, r)).show_ui(ui, |ui| {
                        for (i, r) in st.rows.iter().enumerate().filter(|(_, r)| r.editable) {
                            ui.selectable_value(&mut st.current, Some(i), name(i, r));
                        }
                    });
                }
                if let Some(i) = st.current
                    && let Some(draft) = st.drafts.get_mut(i)
                {
                    ui.push_id((st.doc, h, i), |ui| match st.tab {
                        Tab::Properties => draft.fields.properties(ui, d, h),
                        Tab::Text => draft.fields.text_options(ui, d),
                        Tab::Attribute => {}
                    });
                }
            } else {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    egui::Grid::new("attedit-rows").num_columns(3).striped(true).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                        Text::new(crate::tl!("Tag")).shade(Shade::Muted).show(ui);
                        Text::new(crate::tl!("Prompt")).shade(Shade::Muted).show(ui);
                        Text::new(crate::tl!("Value")).shade(Shade::Muted).show(ui);
                        ui.end_row();
                        for (i, r) in st.rows.iter_mut().enumerate() {
                            let current = st.current == Some(i);
                            let tag = if r.invisible { format!("{} ({})", r.tag, crate::i18n::t("invisible")) } else { r.tag.clone() };
                            let caption = Text::new(tag.clone());
                            let tag_label = if current { caption.role(TypeRole::BodyStrong) } else { caption }.show(ui);
                            Text::new(crate::attentry::prompt_label(&r.tag, &r.prompt).to_string()).show(ui);
                            let mut edit = TextField::new(tag, Bind::bound(&mut r.typed))
                                .id_salt(("attedit", st.doc, st.handle, i))
                                .enabled(r.editable)
                                .width_chars(25)
                                .limit(None)
                                .keeps_on_escape();
                            if r.multiline || r.value.contains(['\n', '\r']) {
                                edit = edit.lines(2);
                            }
                            if current && st.focus {
                                edit = edit.request_focus(FocusRequest::Take);
                            }
                            let resp = edit.show(ui).response.labelled_by(tag_label.id);
                            if !st.focus && craft::ui::runtime::focus::is_focused(ui.ctx(), resp.id) {
                                st.current = Some(i);
                            }
                            if current && st.focus && !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
                                resp.scroll_to_me(Some(egui::Align::Center));
                                st.focus = false;
                            }
                            if !r.editable {
                                let _ = resp.on_disabled_hover_text(crate::tl!("Constant"));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            if let Some(e) = &st.error {
                ui.add_space(4.0);
                Text::new(e.to_string()).tone(Tone::Warn).show(ui);
            }
            ui.add_space(8.0);
            UiRow::new().show(ui, |ui, _| {
                let dirty = !changed(&st.rows).is_empty() || st.drafts.iter().any(Draft::dirty);
                if Button::new(crate::tl!("OK")).show(ui).clicked() {
                    choice = Some("ok");
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    choice = Some("cancel");
                }
                if Button::new(crate::tl!("Apply")).enabled(dirty).show(ui).clicked() {
                    choice = Some("apply");
                }
            });
        },
    );
    match choice {
        Some("ok") => {
            if apply(app) {
                *open = false;
            }
        }
        Some("apply") => {
            apply(app);
        }
        Some(_) => *open = false,
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_geom::Vec3;

    fn row(tag: &str, value: &str, typed: &str, editable: bool) -> Row {
        Row {
            tag: tag.into(),
            prompt: String::new(),
            value: value.into(),
            editable,
            invisible: false,
            multiline: false,
            record: cadcraft_engine::doc::Attrib {
                tag: tag.into(),
                text: cadcraft_engine::doc::Text {
                    insert: Vec3::ZERO,
                    align_pt: None,
                    height: 1.0,
                    value: value.into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: cadcraft_engine::doc::HAlign::Left,
                    valign: cadcraft_engine::doc::VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: !editable,
                prompt: String::new(),
                props: cadcraft_engine::doc::AttribProps::default(),
                multiline: None,
                modes: cadcraft_engine::doc::AttribModes::default(),
            },
            typed: typed.into(),
        }
    }

    #[test]
    fn only_changed_editable_values_are_sent() {
        let rows = [row("A", "1", "1", true), row("B", "2", "3", true), row("C", "x", "y", false)];
        let v = changed(&rows);
        assert_eq!(v.len(), 1);
        assert_eq!(v.get("1"), Some(&json!("3")));
    }
}
