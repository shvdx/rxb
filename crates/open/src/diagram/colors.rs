use merman::theme::{Appearance, ThemeCompiler, ThemeError, ThemeSelection};
use ratatui::style::Color;
use theme::Tints;

const PLAIN_THEME: &str = r#"{
    "schema_version": 2,
    "extends": "studio",
    "form": { "density": "compact", "elevation": "flat" }
}"#;

pub fn selection(tints: Tints) -> Result<ThemeSelection, ThemeError> {
    let appearance = if tints.is_light {
        Appearance::Light
    } else {
        Appearance::Dark
    };

    let document = document(tints).unwrap_or_else(|| PLAIN_THEME.to_owned());

    ThemeCompiler::new()
        .compile_json(document.as_bytes(), Some(appearance))
        .map(ThemeSelection::compiled)
}

fn document(tints: Tints) -> Option<String> {
    let canvas = hex(tints.background)?;
    let ink = hex(tints.text)?;
    let border = hex(tints.rule)?;
    let line = hex(tints.muted)?;

    let [green, yellow, blue, magenta] = tints.tab_bands.map(|(color, _)| color);
    let red = tints.conflict_band.0;
    let solid = hexes(&[blue, green, magenta, red, yellow])?;

    let soft = hexes(&[
        tints.select,
        tints.staged_select,
        tints.branch_select,
        tints.conflict_select,
        tints.found,
    ])?;

    let name = if tints.is_light { "light" } else { "dark" };
    let [blue, green, _, red, yellow] = &solid;
    let [.., note] = &soft;

    let solids = solid.join("\",\"");
    let softs = soft.join("\",\"");

    Some(format!(
        r#"{{
            "schema_version": 2,
            "extends": "studio",
            "form": {{ "density": "compact", "elevation": "flat" }},
            "appearances": {{ "{name}": {{
                "seed": {{
                    "canvas": "{canvas}", "surface": "{canvas}", "ink": "{ink}",
                    "accent": "{blue}", "callout": "{note}", "info": "{blue}",
                    "success": "{green}", "warn": "{yellow}", "danger": "{red}"
                }},
                "roles": {{
                    "surface.container": "{canvas}", "stroke.border": "{border}",
                    "stroke.connector": "{line}", "text.muted": "{line}", "text.callout": "{ink}"
                }},
                "data": {{
                    "ink": ["{solids}"],
                    "fill": ["{softs}", "{solids}"],
                    "fill_ink": "auto"
                }}
            }} }}
        }}"#
    ))
}

fn hexes<const COUNT: usize>(colors: &[Color; COUNT]) -> Option<[String; COUNT]> {
    let hexes: Option<Vec<String>> = colors.iter().copied().map(hex).collect();

    hexes?.try_into().ok()
}

fn hex(color: Color) -> Option<String> {
    match color {
        Color::Rgb(red, green, blue) => Some(format!("#{red:02x}{green:02x}{blue:02x}")),
        _ => None,
    }
}
