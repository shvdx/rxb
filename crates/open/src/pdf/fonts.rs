use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use hayro::hayro_interpret::{
    InterpreterSettings,
    font::{FallbackFontQuery, FontData, FontQuery},
    hayro_cmap::CidFamily,
};
use resvg::usvg::fontdb::{Database, Family, ID, Query, Source, Stretch, Style, Weight};

const JAPANESE: &[&str] = &[
    "Hiragino Mincho ProN",
    "Hiragino Sans",
    "Yu Gothic",
    "MS Gothic",
    "Noto Serif CJK JP",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "IPAGothic",
    "Droid Sans Fallback",
];
const CHINESE_SIMPLE: &[&str] = &[
    "Songti SC",
    "PingFang SC",
    "Hiragino Sans GB",
    "SimSun",
    "Microsoft YaHei",
    "Noto Serif CJK SC",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "WenQuanYi Micro Hei",
    "Droid Sans Fallback",
];
const CHINESE_FULL: &[&str] = &[
    "Songti TC",
    "PingFang TC",
    "MingLiU",
    "Microsoft JhengHei",
    "Noto Serif CJK TC",
    "Noto Sans CJK TC",
    "Noto Sans TC",
    "Droid Sans Fallback",
];
const KOREAN: &[&str] = &[
    "AppleMyungjo",
    "Apple SD Gothic Neo",
    "Batang",
    "Malgun Gothic",
    "Noto Serif CJK KR",
    "Noto Sans CJK KR",
    "Noto Sans KR",
    "NanumGothic",
    "Droid Sans Fallback",
];

static INSTALLED: LazyLock<Database> = LazyLock::new(|| {
    let mut fonts = Database::new();
    fonts.load_system_fonts();

    fonts
});
static READ: LazyLock<Mutex<HashMap<PathBuf, FontData>>> = LazyLock::new(Mutex::default);

pub fn settings() -> InterpreterSettings {
    let default = InterpreterSettings::default();
    let built_in = Arc::clone(&default.font_resolver);

    InterpreterSettings {
        font_resolver: Arc::new(move |query| {
            let installed = match query {
                FontQuery::Standard(_) => None,
                FontQuery::Fallback(query) => installed(query),
            };

            installed.or_else(|| built_in(query))
        }),
        ..default
    }
}

fn installed(query: &FallbackFontQuery) -> Option<(FontData, u32)> {
    let script = query
        .character_collection
        .as_ref()
        .and_then(|collection| families_for(&collection.family));

    let id = named(&INSTALLED, query).or_else(|| {
        let families: Vec<Family> = script?.iter().map(|name| Family::Name(name)).collect();

        find(&INSTALLED, &families, query)
    })?;

    data_of(&INSTALLED, id)
}

fn families_for(collection: &CidFamily) -> Option<&'static [&'static str]> {
    match collection {
        CidFamily::AdobeJapan1 => Some(JAPANESE),
        CidFamily::AdobeGB1 => Some(CHINESE_SIMPLE),
        CidFamily::AdobeCNS1 => Some(CHINESE_FULL),
        CidFamily::AdobeKorea1 => Some(KOREAN),
        _ => None,
    }
}

fn named(fonts: &Database, query: &FallbackFontQuery) -> Option<ID> {
    let names = [
        &query.font_family,
        &query.font_name,
        &query.post_script_name,
    ];

    names.into_iter().flatten().find_map(|name| {
        let family = name.split([',', '-']).next().unwrap_or_default();
        let by_family = find(fonts, &[Family::Name(name), Family::Name(family)], query);

        by_family.or_else(|| {
            let mut faces = fonts.faces();

            faces
                .find(|face| face.post_script_name == *name)
                .map(|face| face.id)
        })
    })
}

fn find(fonts: &Database, families: &[Family], query: &FallbackFontQuery) -> Option<ID> {
    let weight = if query.is_bold {
        Weight::BOLD
    } else {
        Weight(u16::try_from(query.font_weight).unwrap_or(Weight::NORMAL.0))
    };
    let style = if query.is_italic {
        Style::Italic
    } else {
        Style::Normal
    };

    fonts.query(&Query {
        families,
        weight,
        stretch: Stretch::Normal,
        style,
    })
}

fn data_of(fonts: &Database, id: ID) -> Option<(FontData, u32)> {
    let (source, index) = fonts.face_source(id)?;

    let file = match source {
        Source::File(file) | Source::SharedFile(file, _) => file,
        Source::Binary(data) => return Some((data, index)),
    };
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);

    if let Some(data) = read.get(&file) {
        return Some((Arc::clone(data), index));
    }

    let data: FontData = Arc::new(fs::read(&file).ok()?);
    read.insert(file, Arc::clone(&data));

    Some((data, index))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_has_its_fonts_and_the_rest_has_none() {
        assert_eq!(families_for(&CidFamily::AdobeJapan1), Some(JAPANESE));
        assert_eq!(families_for(&CidFamily::AdobeKorea1), Some(KOREAN));
        assert_eq!(families_for(&CidFamily::AdobeIdentity), None);
    }

    #[test]
    fn an_unknown_font_gets_a_built_in_one() {
        let query = FallbackFontQuery {
            font_name: Some("No Such Font-Bold".to_owned()),
            ..FallbackFontQuery::default()
        };
        assert_eq!(named(&Database::new(), &query), None);

        let resolver = settings().font_resolver;
        assert!(resolver(&FontQuery::Fallback(query)).is_some());
    }

    #[test]
    fn an_installed_font_is_found_by_its_name_and_read_once() {
        let Some(face) = INSTALLED.faces().find(|face| !face.families.is_empty()) else {
            return;
        };

        for name in [&face.families[0].0, &face.post_script_name] {
            let query = FallbackFontQuery {
                font_name: Some(name.clone()),
                ..FallbackFontQuery::default()
            };

            assert!(named(&INSTALLED, &query).is_some(), "{name}");
        }

        let (first, _) = data_of(&INSTALLED, face.id).expect("a font");
        let (again, _) = data_of(&INSTALLED, face.id).expect("a font");
        assert!(Arc::ptr_eq(&first, &again));
    }
}
