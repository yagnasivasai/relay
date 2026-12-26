//! Explicit line boxes keep multi-line copy independent of the surrounding toolbar.
use gpui_kit::{FontWeight, Styled, px};

pub(crate) trait RelayStyle: Styled + Sized {
    fn page_heading(self) -> Self {
        self.text_size(px(18.))
            .line_height(px(28.))
            .font_weight(FontWeight::SEMIBOLD)
    }

    fn section_heading(self) -> Self {
        self.body_text().font_weight(FontWeight::SEMIBOLD)
    }

    fn body_text(self) -> Self {
        self.text_size(px(14.)).line_height(px(20.))
    }

    fn caption_text(self) -> Self {
        self.text_size(px(12.)).line_height(px(16.))
    }

    fn field_label(self) -> Self {
        self.caption_text().font_weight(FontWeight::MEDIUM)
    }
}

impl<T: Styled> RelayStyle for T {}
