//! What a view other than the root shows, apart from any toolkit (ADR-0025):
//! the description assistive technology is given
//! ([`crate::semantics`]), which a front end can draw as rows and text.

use super::{LauncherApp, Page};
use crate::message::Message;
use crate::semantics::{Body, Document, Item};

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
    /// The view on screen as rows or text. `None` on the root page, while a
    /// question is asked, and on a view that is a form.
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
            Body::Dialog(_) | Body::Form(_) | Body::ListAndForm(..) => return None,
        };
        Some(ViewModel {
            status: described.status,
            body,
            detail: described.detail,
        })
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
