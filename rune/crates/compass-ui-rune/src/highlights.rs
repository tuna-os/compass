//! The syntax colours of the code blocks on screen, so that a redraw or a
//! scroll does not highlight them again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use compass_ui::highlight::{Run, highlight};

/// A code block's runs, line by line; `None` when none of it has a colour.
pub type Runs = Option<Rc<[Vec<Run>]>>;

/// The blocks highlighted, by language and code, each with whether it has been
/// asked for since the last [`Highlights::sweep`].
#[derive(Default)]
pub struct Highlights {
    held: RefCell<HashMap<(String, String), (Runs, bool)>>,
}

impl Highlights {
    /// `code` in `language`, highlighted the first time it is asked for.
    pub fn runs(&self, language: &str, code: &str) -> Runs {
        let mut held = self.held.borrow_mut();
        let (runs, used) = held
            .entry((language.to_owned(), code.to_owned()))
            .or_insert_with(|| {
                let lines = highlight(&code.split('\n').collect::<Vec<_>>(), language);
                let coloured = lines.iter().flatten().any(|run| run.color.is_some());
                (coloured.then(|| lines.into()), true)
            });
        *used = true;
        runs.clone()
    }

    /// Lets go of what has not been asked for since the last sweep.
    pub fn sweep(&self) {
        self.held
            .borrow_mut()
            .retain(|_, (_, used)| std::mem::take(used));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_drawn_again_is_not_highlighted_again_and_one_gone_is_let_go() {
        let highlights = Highlights::default();
        let first = highlights.runs("rust", "let a = 1;").expect("coloured");
        highlights.sweep();
        let again = highlights.runs("rust", "let a = 1;").expect("coloured");
        assert!(Rc::ptr_eq(&first, &again));
        highlights.sweep();
        highlights.sweep();
        assert!(highlights.held.borrow().is_empty());
    }
}
