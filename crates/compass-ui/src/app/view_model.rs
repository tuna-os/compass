//! What a view other than the root shows, apart from any toolkit (ADR-0025):
//! the description assistive technology is given
//! ([`crate::semantics`]), which a front end can draw as rows and text.

use std::collections::HashMap;
use std::sync::Arc;

use super::row_picture::PictureSource;
use super::view_art::{RowArt, TileSection};
use super::{LauncherApp, Page};
use crate::clipboard_page::{self, DetailContent};
use crate::extension_page::RowIcon;
use crate::file_preview::Content;
use crate::fonts_page::SpecimenLine;
use crate::icons::IconArt;
use crate::message::Message;
use crate::preferences_page::{FieldKey, FieldValue};
use crate::semantics::{Body, Dialog, Document, FieldKind, FieldTarget, Form, Item, List};
use crate::settings_page::{Control, SettingsMessage, alias_key};
use crate::task::Task;

/// What the card shows under the search field on a view.
#[derive(Debug, Clone)]
pub enum ViewBody {
    /// Rows to choose from.
    Rows {
        /// The rows, in order.
        items: Vec<Item>,
        /// Each row's icon and heading, in the same order.
        art: Vec<RowArt>,
        /// The selected one.
        selected: Option<usize>,
    },
    /// Tiles to choose from, in sections.
    Grid {
        /// The sections, in order.
        sections: Vec<TileSection>,
        /// The selected tile's position.
        selected: usize,
    },
    /// Text to read.
    Document(Document),
    /// A font's preview. Its description is a document of the samples, which
    /// says nothing of the font or their styles.
    Specimen {
        /// The line above the samples.
        title: String,
        /// The family they are drawn in.
        family: String,
        /// The samples and rules, in order.
        lines: Vec<SpecimenLine>,
    },
    /// A preference, argument or extension form. The keys that move through
    /// it and submit it are the state's.
    Form(Form),
    /// The settings: the sidebar's pages, and the page shown as a form.
    Settings {
        /// The pages; a press goes to [`super::LauncherApp::sidebar_press`].
        sidebar: List,
        /// The page shown.
        form: Form,
    },
    /// An extension's alert, which Enter and Escape answer.
    Alert(Dialog),
    /// Nothing but the status line.
    Empty,
}

/// A view as rows or text.
#[derive(Debug, Clone)]
pub struct ViewModel {
    /// What the view says about itself: loading, empty, failed, a count.
    pub status: Option<String>,
    /// What is under the search field.
    pub body: ViewBody,
    /// The pane beside the rows.
    pub detail: Option<Document>,
    /// The detail pane's text, where it is quoted as it is: a text file or a
    /// copied text. A front end draws it in place of `detail`'s blocks, which
    /// drop the blank lines and say nothing of it being preformatted.
    pub preformatted: Option<String>,
    /// The view's own filter, above the rows: the clipboard's kinds.
    pub filter: Option<ViewFilter>,
    /// A line under the rows: an extension's toast.
    pub footer: Option<ViewFooter>,
    /// The image being previewed, above the detail pane's words.
    pub picture: Option<PictureSource>,
    /// What has been fetched for the images a text view shows.
    pub art: DocumentArt,
}

/// The fetched images of a text view. A front end draws these and opens
/// nothing else a Markdown text names.
#[derive(Debug, Clone, Default)]
pub struct DocumentArt {
    /// The document's images that can be drawn, by the address the Markdown
    /// writes.
    pub images: HashMap<String, ArtImage>,
    /// A store page's screenshots that have arrived, drawn under its text.
    pub screenshots: Vec<ArtImage>,
}

/// One fetched image.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtImage {
    /// Where its pixels are.
    pub source: PictureSource,
    /// Whether it is a vector image, which is sharp at any size.
    pub scalable: bool,
}

impl ArtImage {
    fn of(icon: &RowIcon) -> Option<Self> {
        let RowIcon::Art { art, .. } = icon else {
            return None;
        };
        Some(Self {
            source: super::row_picture::source(art)?,
            scalable: matches!(art, IconArt::Vector(_) | IconArt::VectorBytes(..)),
        })
    }
}

/// One choice of several that narrows a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFilter {
    /// The choices, by their label.
    pub options: Vec<String>,
    /// The one in force.
    pub chosen: String,
}

/// An extension's toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFooter {
    /// Its title and message.
    pub text: String,
    /// Whether it reports a failure.
    pub failure: bool,
}

impl LauncherApp {
    /// The view on screen as rows, text, a form or an alert. `None` on the
    /// root page and while a question is asked.
    #[must_use]
    pub fn view_model(&self) -> Option<ViewModel> {
        if self.question().is_some() || matches!(self.page, Page::Root) {
            return None;
        }
        let described = self.semantics();
        let grid = self.view_grid();
        let body = match described.body {
            Body::List(list) if grid.is_some() => ViewBody::Grid {
                sections: grid.unwrap_or_default(),
                selected: list.selected.unwrap_or(0),
            },
            Body::List(list) => ViewBody::Rows {
                art: self.view_art(list.items.len()),
                items: list.items,
                selected: list.selected,
            },
            Body::Document(document) => match &self.page {
                Page::FontPreview(page) => ViewBody::Specimen {
                    title: page.title(),
                    family: page.family.clone(),
                    lines: page.lines.clone(),
                },
                _ => ViewBody::Document(document),
            },
            Body::Empty | Body::Pending => ViewBody::Empty,
            Body::Form(form) if matches!(self.page, Page::Preferences(_)) => ViewBody::Form(form),
            Body::Form(mut form) if matches!(self.page, Page::Extension(_)) => {
                form.focused = self.extension_focus(&form);
                ViewBody::Form(form)
            }
            Body::Dialog(alert) if matches!(self.page, Page::Extension(_)) => {
                ViewBody::Alert(alert)
            }
            Body::Form(form) if matches!(self.page, Page::Onboarding(_)) => ViewBody::Form(form),
            Body::ListAndForm(sidebar, form) if matches!(self.page, Page::Settings(_)) => {
                ViewBody::Settings { sidebar, form }
            }
            Body::Dialog(_) | Body::Form(_) | Body::ListAndForm(..) => return None,
        };
        let preformatted = described
            .detail
            .as_ref()
            .and_then(|_| self.view_preformatted());
        Some(ViewModel {
            status: described.status,
            body,
            detail: described.detail,
            preformatted,
            filter: self.view_filter(),
            footer: self.view_footer(),
            picture: self.view_picture(),
            art: self.view_document_art(),
        })
    }

    fn view_document_art(&self) -> DocumentArt {
        let (fetched, screenshots) = match &self.page {
            Page::Extension(page) => (&page.markdown_art, None),
            Page::StoreDetail(page) => (&page.images.art, Some(&page.detail.screenshots)),
            _ => return DocumentArt::default(),
        };
        DocumentArt {
            images: fetched
                .iter()
                .filter_map(|(url, icon)| Some((url.clone(), ArtImage::of(icon)?)))
                .collect(),
            screenshots: screenshots
                .into_iter()
                .flatten()
                .filter_map(|url| ArtImage::of(fetched.get(url)?))
                .collect(),
        }
    }

    fn view_picture(&self) -> Option<PictureSource> {
        let preview = match &self.page {
            Page::Files(page) => page.preview.as_ref(),
            Page::Dmenu(page) => page.preview.as_ref(),
            Page::Clipboard(page) => match page.detail.as_ref()?.pane.as_ref()? {
                DetailContent::Image(bytes) => {
                    return Some(PictureSource::Bytes(Arc::clone(bytes)));
                }
                DetailContent::File(preview) => Some(preview),
                _ => None,
            },
            _ => None,
        };
        match &preview?.content {
            Content::Image(path) => Some(PictureSource::File(path.clone())),
            Content::Text(_) | Content::None => None,
        }
    }

    /// The text the detail pane quotes, when it is a file's or a copied one.
    fn view_preformatted(&self) -> Option<String> {
        let preview = match &self.page {
            Page::Files(page) => page.preview.as_ref()?,
            Page::Dmenu(page) => page.preview.as_ref()?,
            Page::Clipboard(page) => match page.detail.as_ref()?.pane.as_ref()? {
                DetailContent::Text(body) => return Some(body.clone()),
                DetailContent::File(preview) => preview,
                _ => return None,
            },
            _ => return None,
        };
        match &preview.content {
            Content::Text(text) => Some(text.clone()),
            Content::Image(_) | Content::None => None,
        }
    }

    fn view_filter(&self) -> Option<ViewFilter> {
        if let Page::Fonts(page) = &self.page {
            let all = || compass_core::font_browser::ALL_OPTION.to_owned();
            return (!page.options.is_empty()).then(|| ViewFilter {
                options: page.options.clone(),
                chosen: page.category.clone().unwrap_or_else(all),
            });
        }
        let Page::Clipboard(page) = &self.page else {
            return None;
        };
        Some(ViewFilter {
            options: clipboard_page::KIND_FILTERS
                .iter()
                .map(|(label, _, _)| (*label).to_owned())
                .collect(),
            chosen: clipboard_page::filter_for_kind(page.kind).0.to_owned(),
        })
    }

    pub(super) fn view_footer(&self) -> Option<ViewFooter> {
        let Page::Extension(page) = &self.page else {
            return None;
        };
        let toast = page.toast.as_ref()?;
        let mut text = toast.title.clone();
        if !toast.message.is_empty() {
            text.push_str(" — ");
            text.push_str(&toast.message);
        }
        if toast.animated {
            text.push('…');
        }
        Some(ViewFooter {
            text,
            failure: toast.failure,
        })
    }

    /// Whether the search field is drawn: not on the first-run flow, which has
    /// nothing to search.
    #[must_use]
    pub fn shows_search_field(&self) -> bool {
        !matches!(self.page, Page::Onboarding(_))
    }

    /// Narrows the view to the filter's `label`.
    pub fn filter_press(&mut self, label: &str) -> Task<Message> {
        let label = label.to_owned();
        self.update(match self.page {
            Page::Fonts(_) => Message::FontsCategoryChanged(label),
            _ => Message::ClipboardKindChanged(label),
        })
    }

    /// The extension form's field the keyboard is on: where Tab left it, or
    /// else the first that takes anything.
    fn extension_focus(&self, form: &Form) -> Option<usize> {
        let Page::Extension(page) = &self.page else {
            return None;
        };
        page.form_focus
            .filter(|&at| {
                form.fields
                    .get(at)
                    .is_some_and(|field| field.target != FieldTarget::None)
            })
            .or_else(|| {
                form.fields
                    .iter()
                    .position(|field| field.target != FieldTarget::None)
            })
    }

    /// The form on screen, as [`Self::view_model`] gives it.
    fn shown_form(&self) -> Option<Form> {
        match self.view_model()?.body {
            ViewBody::Form(form) | ViewBody::Settings { form, .. } => Some(form),
            _ => None,
        }
    }

    /// The settings control the keyboard is on that holds text, by the key
    /// its draft is kept under.
    fn focused_draft(&self) -> Option<String> {
        let Page::Settings(page) = &self.page else {
            return None;
        };
        match page.focused.as_ref()? {
            control @ Control::Setting(key) if control.field_id().is_some() => Some(key.clone()),
            Control::ItemAlias(id) => Some(alias_key(id)),
            _ => None,
        }
    }

    /// What Enter in a settings text field sends: the draft, to be saved.
    #[must_use]
    pub fn form_submit(&self) -> Option<Message> {
        self.focused_draft()
            .map(|key| Message::Settings(SettingsMessage::DraftSubmitted(key)))
    }

    /// A click on the settings' or the first-run flow's control at `position`
    /// of the form shown, or on its dropdown's `option`.
    pub fn control_press(&mut self, position: usize, option: Option<usize>) -> Task<Message> {
        let task = self.control_request(position, option);
        self.follow_recorder(task)
    }

    fn control_request(&mut self, position: usize, option: Option<usize>) -> Task<Message> {
        let Some(field) = self
            .shown_form()
            .and_then(|form| form.fields.into_iter().nth(position))
        else {
            return Task::none();
        };
        let FieldTarget::Control(control) = field.target else {
            return Task::none();
        };
        let action = match field.kind {
            FieldKind::Text { .. } => accesskit::Action::Focus,
            _ => accesskit::Action::Click,
        };
        match self.page {
            Page::Settings(_) => self.settings_request(control, option, action, None),
            Page::Onboarding(_) => self.onboarding_request(control, option, action),
            _ => Task::none(),
        }
    }

    /// A click on the settings sidebar's `position`th page.
    pub fn sidebar_press(&mut self, position: usize) -> Task<Message> {
        let task = self.settings_sidebar_request(position, accesskit::Action::Click);
        self.follow_recorder(task)
    }

    /// Moves an extension form's keyboard to the next (or previous) field
    /// that takes anything, wrapping round.
    pub(super) fn step_form_focus(&mut self, forward: bool) {
        let Some(form) = self.shown_form() else {
            return;
        };
        let order: Vec<usize> = (0..form.fields.len())
            .filter(|&at| form.fields[at].target != FieldTarget::None)
            .collect();
        let at = form
            .focused
            .and_then(|focused| order.iter().position(|&field| field == focused));
        let count = order.len();
        let next = at.map(|at| order[(at + if forward { 1 } else { count - 1 }) % count]);
        if let Page::Extension(page) = &mut self.page {
            page.form_focus = next;
        }
    }

    /// What the text field at `position` of a form sends when it holds
    /// `text`. The keyboard is then on it.
    #[must_use]
    pub fn form_typed(&mut self, position: usize, text: String) -> Option<Message> {
        if let Page::Preferences(page) = &mut self.page {
            if !page.is_text(position) {
                return None;
            }
            page.focus = Some(position);
            return Some(Message::PreferenceEdited(position, FieldValue::Text(text)));
        }
        let field = self.shown_form()?.fields.into_iter().nth(position)?;
        if let FieldTarget::Control(control) = field.target {
            let release = self.release_url();
            let Page::Settings(page) = &mut self.page else {
                return None;
            };
            page.focused = page.controls(release.as_deref()).get(control).cloned();
            page.menu = None;
            return self
                .focused_draft()
                .map(|key| Message::Settings(SettingsMessage::DraftEdited(key, text)));
        }
        let FieldTarget::Extension(name) = field.target else {
            return None;
        };
        let message = match field.kind {
            FieldKind::Text { .. } => Message::ExtensionFieldEdited(name, text.into()),
            FieldKind::Date { .. } => Message::ExtensionDateEdited(name, text),
            _ => return None,
        };
        if let Page::Extension(page) = &mut self.page {
            page.form_focus = Some(position);
        }
        Some(message)
    }

    /// A click on the field at `position` of a form, or on its `option`: the
    /// keyboard goes there, a checkbox is ticked or unticked, a dropdown takes
    /// its next option, a tag is toggled and a file picker opens the chooser.
    /// Returns what is left to send.
    #[must_use]
    pub fn form_press(&mut self, position: usize, option: Option<usize>) -> Option<Message> {
        if let Page::Preferences(page) = &mut self.page {
            if position < page.fields.len() {
                page.focus = Some(position);
                if !page.is_text(position) {
                    page.field_key(FieldKey::Toggle);
                }
            }
            return None;
        }
        let field = self.shown_form()?.fields.into_iter().nth(position)?;
        let FieldTarget::Extension(name) = field.target else {
            return None;
        };
        if let Page::Extension(page) = &mut self.page {
            page.form_focus = Some(position);
        }
        match field.kind {
            FieldKind::Checkbox { checked } => {
                Some(Message::ExtensionFieldEdited(name, (!checked).into()))
            }
            FieldKind::Dropdown { value, options, .. } => {
                let next = value
                    .and_then(|value| options.iter().position(|title| *title == value))
                    .map_or(0, |at| (at + 1) % options.len().max(1));
                self.extension_choice(&name, Some(next))
            }
            FieldKind::Tags { .. } => self.extension_choice(&name, Some(option?)),
            FieldKind::Files { .. } => self.extension_choice(&name, None),
            _ => None,
        }
    }

    /// What Space sends on an extension form's focused checkbox, dropdown or
    /// file picker. A preference form's Space is the state's own.
    #[must_use]
    pub fn form_space(&mut self) -> Option<Message> {
        if !matches!(self.page, Page::Extension(_)) {
            return None;
        }
        let form = self.shown_form()?;
        let at = form.focused?;
        match form.fields.get(at)?.kind {
            FieldKind::Checkbox { .. } | FieldKind::Dropdown { .. } | FieldKind::Files { .. } => {
                self.form_press(at, None)
            }
            _ => None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::pressed;
    use crate::keys::Named;
    use compass_extension_api::View;
    use compass_extension_api::view::{FieldKind as Kind, FormField, FormItem, FormView};

    fn field(name: &str, kind: Kind) -> FormItem {
        FormItem::Field(Box::new(FormField {
            id: Default::default(),
            name: name.to_owned(),
            title: Some(name.to_owned()),
            error: None,
            info: None,
            autofocus: false,
            value: None,
            echo: None,
            on_change: None,
            kind,
        }))
    }

    fn app() -> LauncherApp {
        let form = FormView {
            items: vec![
                field("title", Kind::Text { placeholder: None }),
                FormItem::Description {
                    id: Default::default(),
                    title: None,
                    text: "A note.".to_owned(),
                },
                field("done", Kind::Checkbox { label: None }),
            ],
            ..FormView::default()
        };
        let mut page = crate::extension_page::ExtensionPage::new(1, "Note");
        page.apply(crate::backend::ExtensionViewState {
            version: 1,
            view: Some(Box::new(View::Form(form))),
            depth: 1,
            ..Default::default()
        });
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        app.page = Page::Extension(Box::new(page));
        app
    }

    fn form(app: &LauncherApp) -> Form {
        app.shown_form().expect("a form")
    }

    fn value(app: &LauncherApp, name: &str) -> Option<serde_json::Value> {
        match &app.page {
            Page::Extension(page) => page.form_values.get(name).cloned(),
            _ => None,
        }
    }

    #[test]
    fn an_extension_forms_keyboard_starts_on_a_field_and_tab_skips_notes() {
        let mut app = app();
        assert_eq!(form(&app).focused, Some(0));
        let _ = app.update(pressed(Named::Tab));
        assert_eq!(form(&app).focused, Some(2));
        let _ = app.update(pressed(Named::Tab));
        assert_eq!(form(&app).focused, Some(0));
    }

    #[test]
    fn typing_and_clicking_an_extension_form_set_its_values() {
        let mut app = app();
        let typed = app.form_typed(0, "milk".to_owned()).expect("a message");
        let _ = app.update(typed);
        assert_eq!(value(&app, "title"), Some("milk".into()));

        let ticked = app.form_press(2, None).expect("a message");
        let _ = app.update(ticked);
        assert_eq!(value(&app, "done"), Some(true.into()));
        assert_eq!(form(&app).focused, Some(2));

        let unticked = app.form_space().expect("Space on the checkbox");
        let _ = app.update(unticked);
        assert_eq!(value(&app, "done"), Some(false.into()));
    }

    fn settings() -> LauncherApp {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        app.page = Page::Settings(Box::new(crate::settings_page::SettingsPage::new(
            compass_core::Config::default(),
            Vec::new(),
            Vec::new(),
            None,
        )));
        app
    }

    #[test]
    fn the_settings_are_a_sidebar_and_a_form_that_a_click_works() {
        let mut app = settings();
        let shown = |app: &LauncherApp| match app.view_model().map(|model| model.body) {
            Some(ViewBody::Settings { sidebar, form }) => (sidebar, form),
            other => panic!("expected the settings, got {other:?}"),
        };
        let (sidebar, form) = shown(&app);
        assert_eq!(sidebar.selected, Some(0));
        let general = form.label;

        let _ = app.sidebar_press(1);
        let (sidebar, form) = shown(&app);
        assert_eq!(sidebar.selected, Some(1));
        assert_ne!(form.label, general);

        let at = form
            .fields
            .iter()
            .position(|field| field.target != FieldTarget::None)
            .expect("a control");
        let _ = app.control_press(at, None);
        assert_eq!(shown(&app).1.focused, Some(at));
    }

    #[test]
    fn the_clipboard_has_a_filter_that_a_press_narrows() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        app.page = Page::Clipboard(Default::default());
        let chosen = |app: &LauncherApp| {
            app.view_model()
                .and_then(|model| model.filter)
                .expect("a filter")
                .chosen
        };
        assert_eq!(chosen(&app), "All");
        let _ = app.filter_press("Images");
        assert_eq!(chosen(&app), "Images");
    }

    #[test]
    fn a_previewed_image_comes_with_the_view() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        let page = crate::clipboard_page::ClipboardPage {
            detail: Some(crate::clipboard_page::Detail {
                id: "1".into(),
                info: None,
                content: None,
                pane: Some(DetailContent::Image(vec![1, 2].into())),
                image: None,
            }),
            ..Default::default()
        };
        app.page = Page::Clipboard(page);
        assert_eq!(
            app.view_model().and_then(|model| model.picture),
            Some(PictureSource::Bytes(vec![1, 2].into()))
        );
    }

    #[test]
    fn a_text_previews_view_model_keeps_every_line_blank_ones_included_on_each_page() {
        use crate::clipboard_page::{ClipboardPage, Detail};
        use crate::dmenu_page::DmenuPage;
        use crate::file_preview::FilePreview;
        use crate::files_page::FilesPage;

        const TEXT: &str = "first\n\n\tindented\n\n\nlast\n";
        let preview = || FilePreview {
            name: "a.txt".to_owned(),
            path: "~/a.txt".to_owned(),
            mime: "text/plain".to_owned(),
            modified: None,
            content: Content::Text(TEXT.to_owned()),
        };
        let clipped = |pane| ClipboardPage {
            status: crate::clipboard_page::Status::Ready,
            rows: vec![crate::backend::ClipboardRow {
                id: "1".to_owned(),
                preview: "first".to_owned(),
                kind: crate::backend::ClipboardRowKind::Text,
                pinned: false,
                url_host: None,
            }],
            detail: Some(Detail {
                id: "1".to_owned(),
                info: None,
                content: None,
                pane: Some(pane),
                image: None,
            }),
            ..ClipboardPage::default()
        };
        let mut dmenu = DmenuPage::loading(1);
        dmenu.apply(Ok(crate::backend::DmenuList {
            content: "/tmp/a.txt".to_owned(),
            ..crate::backend::DmenuList::default()
        }));
        dmenu.preview = Some(preview());

        let mut files = FilesPage::default();
        files.status = crate::files_page::Status::Ready;
        files.rows = vec![crate::backend::FileRow {
            path: "/tmp/a.txt".to_owned(),
            name: "a.txt".to_owned(),
            category: "Documents".to_owned(),
        }];
        files.preview = Some(preview());

        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        for page in [
            Page::Files(files),
            Page::Dmenu(dmenu),
            Page::Clipboard(clipped(DetailContent::Text(TEXT.to_owned()))),
            Page::Clipboard(clipped(DetailContent::File(preview()))),
        ] {
            app.page = page;
            let model = app.view_model().expect("a view");
            assert!(model.detail.is_some());
            assert_eq!(model.preformatted.as_deref(), Some(TEXT));
        }

        app.page = Page::Clipboard(clipped(DetailContent::Error(
            "Data unavailable".to_owned(),
            "gone".to_owned(),
        )));
        assert_eq!(app.view_model().expect("a view").preformatted, None);
    }
}
