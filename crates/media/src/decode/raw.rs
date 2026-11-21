//! Camera RAW: use the JPEG the camera embedded in the file. Developing the actual
//! sensor data is much slower and is not needed for culling.

use rawler::decoders::RawDecodeParams;
use rawler::rawsource::RawSource;

use super::{Decoded, PreviewSource, orient};
use crate::{Error, Result};

pub fn decode(bytes: &[u8], orientation: Option<u8>) -> Result<Decoded> {
    let err = |e: rawler::RawlerError| Error::Decode(format!("rawler: {e}"));

    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source).map_err(err)?;
    let params = RawDecodeParams::default();

    let (mut image, preview_source) =
        if let Some(image) = decoder.full_image(&source, &params).map_err(err)? {
            (image, PreviewSource::RawEmbeddedFull)
        } else if let Some(image) = decoder.preview_image(&source, &params).map_err(err)? {
            (image, PreviewSource::RawEmbeddedPreview)
        } else {
            return Err(Error::NoPreview(
                "RAW file has no embedded JPEG; developing RAW data is not implemented yet".into(),
            ));
        };

    // Fall back to rawler's own EXIF reader for formats nom-exif doesn't parse.
    let orientation = orientation.or_else(|| {
        let metadata = decoder.raw_metadata(&source, &params).ok()?;
        metadata.exif.orientation.and_then(|o| u8::try_from(o).ok())
    });
    orient(&mut image, orientation);
    Ok(Decoded {
        image,
        source: preview_source,
    })
}
