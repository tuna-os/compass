//! An extension's views and prompts, as the fields the Switchblade-based app draws,
//! and what the person entered there turned back into what the engine takes.

use compass_extension_api::View;
use compass_extension_api::action::{ActionItem, ActionPanel, ActionStyle, KeyModifier, Shortcut};
use compass_extension_api::view::{
    Detail, FieldKind, FieldValue, FormField, FormItem, FormView, GridView, ListItem, ListView,
    MetadataItem,
};
use compass_ipc::{PreferenceField, PreferenceFieldKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// One field's value as the app sends it.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub(super) struct Entered {
    pub(super) id: String,
    #[serde(default)]
    pub(super) text: String,
    #[serde(default)]
    pub(super) checked: bool,
}

/// An extension's view, as the fields the app draws.
pub(super) fn screen(view_json: &str) -> Value {
    match serde_json::from_str::<View>(view_json) {
        Ok(View::List(list)) => list_screen(&list),
        Ok(View::Grid(grid)) => grid_screen(&grid),
        Ok(View::Detail(detail)) => detail_screen(&detail),
        Ok(View::Form(form)) => form_screen(&form),
        Err(err) => {
            tracing::warn!(error = %err, "an extension view could not be read");
            json!({ "kind": "unsupported", "name": "unreadable" })
        }
    }
}

fn list_screen(list: &ListView) -> Value {
    let sections: Vec<Value> = list
        .sections
        .iter()
        .enumerate()
        .map(|(number, section)| {
            let items: Vec<Value> = section
                .items
                .iter()
                .enumerate()
                .map(|(row, item)| list_item(item, number, row))
                .collect();
            json!({
                "title": section.title.as_deref().unwrap_or_default(),
                "items": items,
            })
        })
        .collect();
    // With no change handler there is nobody to ask, so the app filters.
    let on_search = list
        .search
        .on_change
        .as_ref()
        .filter(|_| !list.search.host_filtering);
    json!({
        "kind": "list",
        "title": list.navigation_title.as_deref().unwrap_or_default(),
        "placeholder": list.search.placeholder.as_deref().unwrap_or_default(),
        "loading": list.is_loading,
        "on_search": on_search.map(|handler| handler.as_str()),
        "show_detail": list.show_detail,
        "empty": list.empty_state.as_ref().map(|empty| json!({
            "title": empty.title,
            "message": empty.description.as_deref().unwrap_or_default(),
        })),
        "sections": sections,
        "actions": actions(list.actions.as_ref()),
    })
}

fn list_item(item: &ListItem, section: usize, row: usize) -> Value {
    let accessory: Vec<&str> = item
        .accessories
        .iter()
        .filter_map(|accessory| accessory.text.as_deref().or(accessory.tag.as_deref()))
        .collect();
    let detail = item
        .detail
        .as_ref()
        .and_then(|detail| detail.markdown.as_deref());
    json!({
        // The extension's own key keeps the selection across renders.
        "id": item.key.clone().unwrap_or_else(|| format!("{section}:{row}")),
        "title": item.title,
        "subtitle": item.subtitle.as_deref().unwrap_or_default(),
        "accessory": accessory.join("  "),
        "keywords": item.keywords,
        "detail": detail.unwrap_or_default(),
        "actions": actions(item.actions.as_ref()),
    })
}

/// A grid as titled tiles. The app's grid has no sections, and pictures are
/// not sent yet.
fn grid_screen(grid: &GridView) -> Value {
    let items: Vec<Value> = grid
        .sections
        .iter()
        .enumerate()
        .flat_map(|(number, section)| {
            section.items.iter().enumerate().map(move |(row, item)| {
                json!({
                    "id": item.key.clone().unwrap_or_else(|| format!("{number}:{row}")),
                    "title": item.title,
                    "subtitle": item.subtitle.as_deref().unwrap_or_default(),
                    "keywords": item.keywords,
                    "actions": actions(item.actions.as_ref()),
                })
            })
        })
        .collect();
    let on_search = grid
        .search
        .on_change
        .as_ref()
        .filter(|_| !grid.search.host_filtering);
    let columns = grid
        .columns
        .or_else(|| grid.sections.iter().find_map(|section| section.columns))
        .unwrap_or(5);
    json!({
        "kind": "grid",
        "title": grid.navigation_title.as_deref().unwrap_or_default(),
        "placeholder": grid.search.placeholder.as_deref().unwrap_or_default(),
        "loading": grid.is_loading,
        "on_search": on_search.map(|handler| handler.as_str()),
        "columns": columns.min(8),
        "empty": grid.empty_state.as_ref().map(|empty| json!({
            "title": empty.title,
            "message": empty.description.as_deref().unwrap_or_default(),
        })),
        "items": items,
        "actions": actions(grid.actions.as_ref()),
    })
}

fn detail_screen(detail: &Detail) -> Value {
    let metadata: Vec<Value> = detail.metadata.iter().map(metadata_row).collect();
    json!({
        "kind": "detail",
        "title": detail.navigation_title.as_deref().unwrap_or_default(),
        "loading": detail.is_loading,
        "markdown": detail.markdown.as_deref().unwrap_or_default(),
        "metadata": metadata,
        "actions": actions(detail.actions.as_ref()),
    })
}

fn metadata_row(item: &MetadataItem) -> Value {
    match item {
        MetadataItem::Label { title, text, .. } => {
            json!({ "row": "label", "title": title, "text": text })
        }
        MetadataItem::Link {
            title,
            text,
            target,
        } => json!({ "row": "link", "title": title, "text": text, "url": target }),
        MetadataItem::TagList { title, tags } => {
            let tags: Vec<&str> = tags.iter().map(|tag| tag.text.as_str()).collect();
            json!({ "row": "tags", "title": title, "tags": tags })
        }
        MetadataItem::Separator => json!({ "row": "separator" }),
    }
}

/// A form's inputs. Its static text is not drawn: the app's form has none.
fn form_screen(form: &FormView) -> Value {
    let fields: Vec<Value> = form_fields(form).map(form_field).collect();
    json!({
        "kind": "form",
        "title": form.navigation_title.as_deref().unwrap_or_default(),
        "loading": form.is_loading,
        "fields": fields,
        "actions": actions(form.actions.as_ref()),
    })
}

fn form_fields(form: &FormView) -> impl Iterator<Item = &FormField> {
    form.items.iter().filter_map(|item| match item {
        FormItem::Field(field) => Some(field.as_ref()),
        _ => None,
    })
}

fn form_field(field: &FormField) -> Value {
    let mut options: Vec<Value> = Vec::new();
    let mut chosen = None;
    let mut box_label = None;
    let (kind, placeholder) = match &field.kind {
        FieldKind::Text { placeholder } => ("text", placeholder.as_deref()),
        FieldKind::Password { placeholder } => ("secret", placeholder.as_deref()),
        FieldKind::TextArea { placeholder, .. } => ("textarea", placeholder.as_deref()),
        FieldKind::Checkbox { label } => {
            box_label = label.as_deref();
            ("checkbox", None)
        }
        FieldKind::Dropdown(dropdown) => {
            options = dropdown
                .sections
                .iter()
                .flat_map(|section| &section.options)
                .map(|option| json!({ "value": option.value, "label": option.title }))
                .collect();
            chosen = dropdown.value.clone();
            ("dropdown", dropdown.placeholder.as_deref())
        }
        FieldKind::TagPicker { .. } => ("text", Some("Tags, separated by commas")),
        FieldKind::DatePicker { .. } => ("text", Some("YYYY-MM-DD")),
        FieldKind::FilePicker { .. } => ("text", Some("File paths, separated by commas")),
    };
    let value = match &field.value {
        Some(FieldValue::Text(text) | FieldValue::Date(text)) => text.clone(),
        Some(FieldValue::Integer(number)) => number.to_string(),
        Some(FieldValue::Paths(all) | FieldValue::Values(all)) => all.join(", "),
        Some(FieldValue::Bool(_) | FieldValue::Empty) | None => chosen.unwrap_or_default(),
    };
    json!({
        "id": field.name,
        "input": kind,
        "label": field.title.as_deref().or(box_label).unwrap_or(&field.name),
        "placeholder": placeholder.unwrap_or_default(),
        "value": value,
        "checked": matches!(field.value, Some(FieldValue::Bool(true))),
        "error": field.error.as_deref().unwrap_or_default(),
        "options": options,
    })
}

/// What was entered in an extension's form, as its submit handler takes it.
pub(super) fn form_values(form: &FormView, entered: &[Entered]) -> Map<String, Value> {
    let mut values = Map::new();
    for field in form_fields(form) {
        let Some(given) = entered.iter().find(|given| given.id == field.name) else {
            continue;
        };
        let value = match field.kind {
            FieldKind::Checkbox { .. } => Value::Bool(given.checked),
            FieldKind::TagPicker { .. } | FieldKind::FilePicker { .. } => given
                .text
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect(),
            _ => Value::String(given.text.clone()),
        };
        values.insert(field.name.clone(), value);
    }
    values
}

/// The form for a command that needs preferences or arguments before it runs.
pub(super) fn prompt_screen(title: &str, fields: &[PreferenceField]) -> Value {
    let fields: Vec<Value> = fields.iter().map(prompt_field).collect();
    json!({
        "kind": "form",
        "title": title,
        "fields": fields,
        "actions": [{ "id": "engine:save", "title": "Continue" }],
    })
}

fn prompt_field(field: &PreferenceField) -> Value {
    let mut options: Vec<Value> = Vec::new();
    let kind = match &field.kind {
        PreferenceFieldKind::Text | PreferenceFieldKind::Unsupported { .. } => "text",
        PreferenceFieldKind::Password => "secret",
        PreferenceFieldKind::Checkbox { .. } => "checkbox",
        PreferenceFieldKind::Dropdown { options: all } => {
            options = all
                .iter()
                .map(|(title, value)| json!({ "value": value, "label": title }))
                .collect();
            "dropdown"
        }
    };
    let stored = stored_value(field);
    // A stored password is kept rather than sent to be shown.
    let value = match (&field.kind, &stored) {
        (PreferenceFieldKind::Password, _) => String::new(),
        (_, Some(Value::String(text))) => text.clone(),
        _ => String::new(),
    };
    let placeholder = if field.placeholder.is_empty() {
        &field.description
    } else {
        &field.placeholder
    };
    json!({
        "id": field.name,
        "input": kind,
        "label": field.title,
        "placeholder": placeholder,
        "value": value,
        "checked": stored == Some(Value::Bool(true)),
        "options": options,
    })
}

fn stored_value(field: &PreferenceField) -> Option<Value> {
    field
        .value_json
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
}

/// What was entered at a prompt, by preference or argument name. What the app
/// could not edit, or a password left empty, keeps its stored value.
pub(super) fn prompt_values(
    fields: &[PreferenceField],
    entered: &[Entered],
) -> Map<String, Value> {
    let mut values = Map::new();
    for field in fields {
        let given = entered.iter().find(|given| given.id == field.name);
        let value = match (&field.kind, given) {
            (PreferenceFieldKind::Unsupported { .. }, _) | (_, None) => stored_value(field),
            (PreferenceFieldKind::Password, Some(given)) if given.text.is_empty() => {
                stored_value(field)
            }
            (PreferenceFieldKind::Checkbox { .. }, Some(given)) => {
                Some(Value::Bool(given.checked))
            }
            (_, Some(given)) => Some(Value::String(given.text.clone())),
        };
        if let Some(value) = value {
            values.insert(field.name.clone(), value);
        }
    }
    values
}

/// A panel as one flat list; a submenu's entries carry its title.
fn actions(panel: Option<&ActionPanel>) -> Vec<Value> {
    let mut found = Vec::new();
    for section in panel.iter().flat_map(|panel| &panel.sections) {
        push_actions(&section.items, "", &mut found);
    }
    found
}

fn push_actions(items: &[ActionItem], prefix: &str, found: &mut Vec<Value>) {
    for item in items {
        match item {
            ActionItem::Action(action) => found.push(json!({
                // The handler is what running the action sends back.
                "id": action.handler.as_str(),
                "title": format!("{prefix}{}", action.title),
                "shortcut": action.shortcut.as_ref().map(shortcut).unwrap_or_default(),
                "destructive": action.style == ActionStyle::Destructive,
            })),
            ActionItem::Submenu(menu) => {
                let prefix = format!("{prefix}{} › ", menu.title);
                push_actions(&menu.items, &prefix, found);
            }
        }
    }
}

/// A shortcut as the app writes one, such as `primary+shift+c`.
fn shortcut(shortcut: &Shortcut) -> String {
    let mut parts: Vec<&str> = shortcut
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            KeyModifier::Cmd => "primary",
            KeyModifier::Ctrl => "ctrl",
            KeyModifier::Alt => "alt",
            KeyModifier::Shift => "shift",
            KeyModifier::Meta => "super",
        })
        .collect();
    parts.push(shortcut.key.as_str());
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use compass_extension_api::action::{Action, ActionSection};
    use compass_extension_api::view::ListSection;

    use super::*;

    fn list_with(item: ListItem) -> View {
        View::List(ListView {
            sections: vec![ListSection {
                items: vec![item],
                ..ListSection::default()
            }],
            ..ListView::default()
        })
    }

    #[test]
    fn a_list_keeps_its_rows_and_actions() {
        let panel = ActionPanel {
            sections: vec![ActionSection {
                items: vec![ActionItem::Action(
                    Action::new("Act", "h1")
                        .with_shortcut(Shortcut::new([KeyModifier::Cmd], "return")),
                )],
                ..ActionSection::default()
            }],
            ..ActionPanel::default()
        };
        let item = ListItem::new("hello").with_key("h").with_actions(panel);
        let json = serde_json::to_string(&list_with(item)).unwrap();

        let drawn = screen(&json);

        assert_eq!(drawn["kind"], "list");
        let row = &drawn["sections"][0]["items"][0];
        assert_eq!(row["id"], "h");
        assert_eq!(row["title"], "hello");
        assert_eq!(row["actions"][0]["id"], "h1");
        assert_eq!(row["actions"][0]["title"], "Act");
        assert_eq!(row["actions"][0]["shortcut"], "primary+return");
    }

    #[test]
    fn a_row_without_a_key_is_named_by_its_place() {
        let json = serde_json::to_string(&list_with(ListItem::new("hello"))).unwrap();
        assert_eq!(screen(&json)["sections"][0]["items"][0]["id"], "0:0");
    }

    #[test]
    fn what_cannot_be_read_is_said_to_be_unsupported() {
        assert_eq!(screen("{}")["kind"], "unsupported");
    }

    #[test]
    fn a_prompt_keeps_a_password_that_was_left_empty() {
        let fields = vec![
            PreferenceField {
                name: "token".into(),
                title: "API Token".into(),
                description: String::new(),
                placeholder: String::new(),
                required: true,
                kind: PreferenceFieldKind::Password,
                value_json: Some("\"kept\"".into()),
            },
            PreferenceField {
                name: "limit".into(),
                title: "Limit".into(),
                description: String::new(),
                placeholder: String::new(),
                required: false,
                kind: PreferenceFieldKind::Text,
                value_json: Some("\"20\"".into()),
            },
        ];
        let entered = [
            Entered {
                id: "token".into(),
                ..Entered::default()
            },
            Entered {
                id: "limit".into(),
                text: "5".into(),
                checked: false,
            },
        ];

        let drawn = prompt_screen("Needs Token", &fields);
        let values = prompt_values(&fields, &entered);

        assert_eq!(drawn["fields"][0]["input"], "secret");
        assert_eq!(drawn["fields"][0]["value"], "");
        assert_eq!(values["token"], "kept");
        assert_eq!(values["limit"], "5");
    }
}
