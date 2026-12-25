//! What a view other than the root shows, apart from any toolkit (ADR-0025):
//! the description assistive technology is given
//! ([`crate::semantics`]), which a front end can draw as rows and text.

use super::{LauncherApp, Page};
use crate::message::Message;
use crate::preferences_page::{FieldKey, FieldValue};
use crate::semantics::{Body, Document, Form, Item};

/// What the card shows under the search field on a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewBody {
    /// Rows to choose from.
    Rows {
        /// The rows, in order.
        items: Vec<Item>,
        /// The selected one.
        selected: Option<usize>,
    },
    /// Text to read.
    Document(Document),
    /// A preference or argument form. The keys that move through it and
    /// submit it are the state's.
    Form(Form),
    /// Nothing but the status line.
    Empty,
}

/// A view as rows or text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewModel {
    /// What the view says about itself: loading, empty, failed, a count.
    pub status: Option<String>,
    /// What is under the search field.
    pub body: ViewBody,
    /// The pane beside the rows.
    pub detail: Option<Document>,
}

impl LauncherApp {
    /// The view on screen as rows, text or a form. `None` on the root page,
    /// while a question is asked, and on the settings and extension forms,
    /// which this does not describe well enough to work.
    #[must_use]
    pub fn view_model(&self) -> Option<ViewModel> {
        if self.question().is_some() || matches!(self.page, Page::Root) {
            return None;
        }
        let described = self.semantics();
        let body = match described.body {
            Body::List(list) => ViewBody::Rows {
                items: list.items,
                selected: list.selected,
            },
            Body::Document(document) => ViewBody::Document(document),
            Body::Empty | Body::Pending => ViewBody::Empty,
            Body::Form(form) if matches!(self.page, Page::Preferences(_)) => ViewBody::Form(form),
            Body::Dialog(_) | Body::Form(_) | Body::ListAndForm(..) => return None,
        };
        Some(ViewModel {
            status: described.status,
            body,
            detail: described.detail,
        })
    }

    /// What the text field at `position` of a preference form sends when
    /// it holds `text`. The keyboard is then on it.
    #[must_use]
    pub fn form_typed(&mut self, position: usize, text: String) -> Option<Message> {
        let Page::Preferences(page) = &mut self.page else {
            return None;
        };
        if !page.is_text(position) {
            return None;
        }
        page.focus = Some(position);
        Some(Message::PreferenceEdited(position, FieldValue::Text(text)))
    }

    /// A click on the field at `position` of a preference form: the keyboard
    /// goes there, a checkbox is ticked or unticked, and a dropdown takes its
    /// next option.
    pub fn form_press(&mut self, position: usize) {
        let Page::Preferences(page) = &mut self.page else {
            return;
        };
        if position < page.fields.len() {
            page.focus = Some(position);
            if !page.is_text(position) {
                page.field_key(FieldKey::Toggle);
            }
        }
    }

    /// The configured or desktop font family, when one is set.
    #[must_use]
    pub fn font_family(&self) -> Option<&str> {
        self.view.font_family.as_deref()
    }

    /// The search field's placeholder and text, as the view on screen has
    /// them.
    #[must_use]
    pub fn field(&self) -> (&str, &str) {
        let (placeholder, value, _) = self.search_field();
        (placeholder, value)
    }

    /// What typing `text` in the search field sends; `None` where the field
    /// is read-only.
    #[must_use]
    pub fn typed(&self, text: String) -> Option<Message> {
        self.search_field().2.map(|typed| typed(text))
    }
}
