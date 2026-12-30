//! Inert PDF pages.
use super::*;

pub(super) struct PdfPage {
    bytes: Arc<[u8]>,
    page: usize,
    count: usize,
    image: Option<Arc<Image>>,
}

fn raster(bytes: &[u8], index: usize) -> Option<(usize, Arc<Image>)> {
    use hayro::{
        hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE, PixmapSettings, RenderCache,
    };
    use image::ImageEncoder as _;
    let pdf = Pdf::new(bytes.to_vec()).ok()?;
    let pages = pdf.pages();
    let page = pages.get(index)?;
    let (width, height) = page.render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
        return None;
    }
    let scale = (2048. / width.max(height)).min(3.);
    let bitmap = hayro::render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            bitmap.data_as_u8_slice(),
            bitmap.width().into(),
            bitmap.height().into(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some((
        pages.len(),
        Arc::new(Image::from_bytes(ImageFormat::Png, png)),
    ))
}

impl ViewerPane {
    pub(super) fn retry_pdf(&mut self, key: &PaneKey, cx: &mut Context<Workspace>) -> bool {
        let Some(Shown::Pdf(page)) = &self.shown else {
            return false;
        };
        self.turn_pdf(key, page.page, cx);
        true
    }

    pub(super) fn preview(&self, name: &str, bytes: &Arc<[u8]>) -> Option<Shown> {
        if name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
        {
            return Some(Shown::Pdf(PdfPage {
                bytes: bytes.clone(),
                page: 0,
                count: 0,
                image: None,
            }));
        }
        None
    }

    pub(super) fn turn_pdf(&mut self, key: &PaneKey, index: usize, cx: &mut Context<Workspace>) {
        let Some(Shown::Pdf(page)) = &mut self.shown else {
            return;
        };
        self.failure = None;
        page.page = index;
        page.image = None;
        let (key, bytes) = (key.clone(), page.bytes.clone());
        self.syntax_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    std::panic::catch_unwind(|| raster(&bytes, index))
                        .ok()
                        .flatten()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.viewers.get_mut(&key) else {
                    return;
                };
                let Some(Shown::Pdf(page)) = &mut entry.shown else {
                    return;
                };
                if page.page != index {
                    return;
                }
                if let Some((count, image)) = result {
                    page.count = count;
                    page.image = Some(image);
                } else {
                    entry.failure = Some(
                        "Cannot display this PDF page. The file may be encrypted or damaged."
                            .into(),
                    );
                }
                cx.notify()
            });
        }));
        cx.notify();
    }
}

impl Workspace {
    pub(super) fn pdf_controls(&self, key: &PaneKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Shown::Pdf(page)) = &self.viewers.get(key)?.shown else {
            return None;
        };
        if page.count < 2 {
            return None;
        }
        let mut row = div().flex().gap_1().items_center().child(format!(
            "{} / {}",
            page.page + 1,
            page.count
        ));
        for (id, icon, label, at) in [
            (
                "previous",
                IconName::ChevronLeft,
                "Previous page",
                page.page.checked_sub(1),
            ),
            (
                "next",
                IconName::ChevronRight,
                "Next page",
                (page.page + 1 < page.count).then_some(page.page + 1),
            ),
        ] {
            let key = key.clone();
            row = row.child(
                Button::new(SharedString::from(format!("pdf-{id}-{key}")))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(icon))
                    .tooltip(label)
                    .disabled(at.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let (Some(entry), Some(index)) = (this.viewers.get_mut(&key), at) {
                            entry.turn_pdf(&key, index, cx)
                        }
                    })),
            );
        }
        Some(row.into_any_element())
    }
}
impl PdfPage {
    pub(super) fn render(&self) -> Option<AnyElement> {
        let image = self.image.clone()?;
        Some(
            div()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .p_2()
                .child(
                    img(image)
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::raster;
    #[test]
    fn rejects_invalid_pages() {
        assert!(raster(b"invalid", 0).is_none());
    }
    #[test]
    fn rasterizes_the_requested_page_only() {
        use std::fmt::Write as _;
        let mut pdf = String::from("%PDF-1.4\n");
        let mut xref = String::from("xref\n0 5\n0000000000 65535 f \n");
        for (i, obj) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 40] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 60] >>",
        ]
        .iter()
        .enumerate()
        {
            writeln!(xref, "{:010} 00000 n ", pdf.len()).unwrap();
            writeln!(pdf, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
        }
        let offset = pdf.len();
        write!(
            pdf,
            "{xref}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF\n"
        )
        .unwrap();
        let (count, page) = raster(pdf.as_bytes(), 1).expect("second page");
        assert_eq!(count, 2);
        let bitmap = image::load_from_memory(&page.bytes).unwrap();
        assert!(bitmap.height() > bitmap.width());
        assert!(raster(pdf.as_bytes(), 2).is_none());
    }
}
