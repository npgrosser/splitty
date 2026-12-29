//! Inert PDF pages and a player for a single recording. Neither receives a
//! file name, a host address, or a way back into the workspace.
use super::*;

use base64::Engine as _;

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

/// Build the player's source as ranges arrive. The partial base64 group
/// crosses chunk boundaries so padding occurs only once, at the end.
pub(super) struct Player {
    page: String,
    tag: &'static str,
    tail: Vec<u8>,
    size: usize,
    offset: usize,
    version: String,
}
impl Player {
    pub(super) fn new(mime: &str, size: usize, version: &str) -> Self {
        let tag = if mime.starts_with("video/") {
            "video"
        } else {
            "audio"
        };
        let mut page = format!(
            r#"<!doctype html><meta charset="utf-8"><style>
    :root{{color-scheme:dark}} body{{margin:0;height:100vh;display:grid;place-items:center;background:#101114;color:#eee;font:14px system-ui}}
    video{{width:100%;height:100vh}}audio{{width:min(90%,560px)}}main{{width:100%;text-align:center}}canvas{{display:block;margin:auto;width:min(90%,560px);height:88px}}
    </style><main><{tag} controls playsinline preload="metadata" src="data:{mime};base64,"#
        );
        page.reserve(size.div_ceil(3) * 4);
        Self {
            page,
            tag,
            tail: Vec::new(),
            size,
            offset: 0,
            version: version.into(),
        }
    }
    pub(super) fn accepts(&self, offset: usize, size: usize, version: &str) -> bool {
        offset == self.offset && size == self.size && version == self.version
    }
    pub(super) fn progress(&self) -> String {
        format!("Loading {}%…", 100 * self.offset / self.size.max(1))
    }
    pub(super) fn append(&mut self, bytes: &[u8]) {
        self.offset += bytes.len();
        self.tail.extend_from_slice(bytes);
        let whole = self.tail.len() / 3 * 3;
        base64::engine::general_purpose::STANDARD
            .encode_string(&self.tail[..whole], &mut self.page);
        self.tail.drain(..whole);
    }
    pub(super) fn finish(self) -> Arc<str> {
        let Self {
            mut page,
            tag,
            tail,
            ..
        } = self;
        base64::engine::general_purpose::STANDARD.encode_string(tail, &mut page);
        page.push_str(&format!(r#""></{tag}><p hidden>This format or codec is unavailable on this device.</p></main>
    <script>const media=document.querySelector('{tag}');const fail=()=>document.querySelector('p').hidden=false;
    media.addEventListener('error',fail);if(media.error)fail();</script>"#));
        if tag == "audio" {
            page.push_str(r#"<script>
        const canvas=document.createElement('canvas');canvas.width=1120;canvas.height=176;media.before(canvas);
        const ctx=canvas.getContext('2d');let analyser;
        function draw(){
          const bars=new Uint8Array(128);if(analyser)analyser.getByteFrequencyData(bars);
          ctx.clearRect(0,0,1120,176);ctx.fillStyle='#86caba';
          bars.forEach((v,i)=>{const h=4+v*.63;ctx.fillRect(8+i*8.6,88-h/2,5,h)});
          if(!media.paused)requestAnimationFrame(draw)
        }
        draw();media.addEventListener('play',()=>{
          if(!analyser && window.AudioContext){const audio=new AudioContext();analyser=audio.createAnalyser();
            analyser.fftSize=256;audio.createMediaElementSource(media).connect(analyser);analyser.connect(audio.destination);audio.resume()}
          draw()
        })</script>"#);
        }
        page.into()
    }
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
    use super::{raster, Player};
    fn player(mime: &str, bytes: &[u8]) -> std::sync::Arc<str> {
        let mut player = Player::new(mime, bytes.len(), "v1");
        for chunk in bytes.chunks(4) {
            player.append(chunk)
        }
        player.finish()
    }
    #[test]
    fn player_contains_only_the_chosen_bytes() {
        let page = player("video/mp4", b"</video><script>unexpected()");
        assert!(!page.contains("unexpected"));
        assert!(page.contains("<video controls"));
        assert!(player("audio/mpeg", b"x").contains("<audio controls"));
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
