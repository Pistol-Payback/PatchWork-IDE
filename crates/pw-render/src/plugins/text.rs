//! `text@1`: the text viewer — the view every file has (registered for `*` at the lowest
//! priority, ADR 0016/0017). A renderer like any other on the canvas protocol: the page draws the
//! text (the shared editor, DOM-only), so it retains no display list in the canvas; it owns the
//! right rail while a file is open in it: the file's facts and the views that can open it.

use std::path::PathBuf;

use crate::{Push, Rail, RenderCore, RenderPlugin};

#[derive(Debug, Default)]
pub struct TextView {
    /// The file shown (the last one opened in it).
    path: Option<PathBuf>,
}

impl RenderPlugin for TextView {
    fn id(&self) -> &'static str {
        "text@1"
    }

    fn push(&mut self, push: &Push, _core: &mut dyn RenderCore) -> bool {
        if let Push::Open { path } = push {
            self.path = Some(path.to_path_buf());
        }
        false
    }

    fn rail(&self, core: &dyn RenderCore) -> Rail {
        match self.path.as_deref().and_then(|p| core.file_facts(p)) {
            Some(f) => Rail::File(Box::new(f)),
            None => Rail::Empty,
        }
    }
}
