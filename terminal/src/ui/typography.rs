//! Explicit line boxes keep multi-line copy independent of the surrounding toolbar.
use super::{Density, density};
use gpui_kit::{App, FontWeight, Styled, px};

pub(crate) trait RelayStyle: Styled + Sized {
    fn page_heading(self, cx: &App) -> Self {
        let height = match density(cx) {
            Density::Compact => 24.,
            Density::Standard => 28.,
        };
        self.text_size(px(18.))
            .line_height(px(height))
            .font_weight(FontWeight::SEMIBOLD)
    }

    fn section_heading(self, cx: &App) -> Self {
        self.body_text(cx).font_weight(FontWeight::SEMIBOLD)
    }

    fn body_text(self, cx: &App) -> Self {
        let height = match density(cx) {
            Density::Compact => 18.,
            Density::Standard => 20.,
        };
        self.text_size(px(14.)).line_height(px(height))
    }

    fn caption_text(self) -> Self {
        self.text_size(px(12.)).line_height(px(16.))
    }

    fn field_label(self) -> Self {
        self.caption_text().font_weight(FontWeight::MEDIUM)
    }
}

impl<T: Styled> RelayStyle for T {}
