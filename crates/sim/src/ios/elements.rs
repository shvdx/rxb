use std::{fmt, io};

use crate::common::{
    shape::{Point, Rect},
    turn::Turn,
};

const NAME_MAX: usize = 500;
const PASSIVE: [&str; 4] = ["text", "heading", "image", "group"];

const LOOK: (f64, f64) = (44.0, 20.0);

const POINTS: [(f64, f64); 9] = [
    (0.5, 0.5),
    (0.25, 0.5),
    (0.75, 0.5),
    (0.5, 0.25),
    (0.5, 0.75),
    (0.1, 0.5),
    (0.9, 0.5),
    (0.5, 0.1),
    (0.5, 0.9),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub depth: usize,
    pub role: String,
    pub label: String,
    pub value: String,
    pub id: String,

    pub area: Rect,
    pub tap_at: Point,
    pub is_enabled: bool,
    pub is_selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub app: String,
    pub size: (f64, f64),
    pub elements: Vec<Element>,
}

impl Element {
    fn name(&self) -> &str {
        if self.label.is_empty() {
            &self.value
        } else {
            &self.label
        }
    }

    fn is_shown(&self) -> bool {
        let has_text = !self.name().is_empty() || !self.id.is_empty();

        match self.role.as_str() {
            "group" | "image" => !self.label.is_empty(),
            _ => has_text,
        }
    }

    fn is_passive(&self) -> bool {
        PASSIVE.contains(&self.role.as_str())
    }

    fn visible(&self, size: (f64, f64)) -> Option<Rect> {
        let (left, top) = (self.area.x.max(0.0), self.area.y.max(0.0));
        let width = (self.area.x + self.area.width).min(size.0) - left;
        let height = (self.area.y + self.area.height).min(size.1) - top;

        (width >= 1.0 && height >= 1.0).then_some(Rect {
            x: left,
            y: top,
            width,
            height,
        })
    }
}

impl Reading {
    pub fn fits(&self, (width, height): (f64, f64)) -> bool {
        self.size.0 <= width + 1.0 && self.size.1 <= height + 1.0
    }

    pub fn is_systems(&self) -> bool {
        self.app.trim().is_empty()
    }

    pub fn turn(&mut self, turn: Turn) {
        self.size = turn.size(self.size);

        for element in &mut self.elements {
            element.area = turn.rect_in_window(element.area, self.size);
            element.tap_at = turn
                .back()
                .point_on_phone(element.tap_at, turn.size(self.size));
        }
    }

    pub fn empty_group_points(&self, index: usize) -> Vec<Point> {
        let element = &self.elements[index];
        let has_child = self
            .elements
            .get(index + 1)
            .is_some_and(|next| next.depth > element.depth);

        if element.role != "group" || has_child {
            return Vec::new();
        }

        let Some(visible) = element.visible(self.size) else {
            return Vec::new();
        };

        let (columns, rows) = (
            (visible.width / LOOK.0) as u32,
            (visible.height / LOOK.1) as u32,
        );
        let grid = (0..rows).flat_map(|row| (0..columns).map(move |column| (column, row)));

        grid.map(|(column, row)| Point {
            x: visible.x + (f64::from(column) + 0.5) * LOOK.0,
            y: visible.y + (f64::from(row) + 0.5) * LOOK.1,
        })
        .collect()
    }

    pub fn is_missing(&self, found: &Element, at: Point) -> bool {
        let is_listed = self.elements.iter().any(|element| {
            (&element.role, &element.label, element.area) == (&found.role, &found.label, found.area)
        });

        found.role != "group" && found.area.has(at.x, at.y) && !is_listed
    }

    fn shown(&self) -> impl Iterator<Item = (&Element, Point)> {
        let elements = self.elements.iter().enumerate();
        let shown = elements.filter(|(_, element)| element.is_shown());

        shown.filter_map(|(index, element)| Some((element, self.free_point(index)?)))
    }

    fn free_point(&self, index: usize) -> Option<Point> {
        let Element { tap_at, area, .. } = self.elements[index];
        let visible = self.elements[index].visible(self.size)?;

        let is_inside = area.has(tap_at.x, tap_at.y) && visible.has(tap_at.x, tap_at.y);
        let first = is_inside.then_some(tap_at);
        let others = POINTS.map(|(x, y)| Point {
            x: visible.x + x * visible.width,
            y: visible.y + y * visible.height,
        });
        let points: Vec<Point> = first.into_iter().chain(others).collect();

        let above = || {
            self.elements[index + 1..]
                .iter()
                .filter(|above| !above.is_passive())
        };
        let is_free = |at: &&Point| !above().any(|above| above.area.has(at.x, at.y));

        points.iter().find(is_free).or(points.first()).copied()
    }

    fn line(&self, element: &Element, at: Point) -> String {
        let mut line = element.role.clone();
        let twins = self.shown().filter(|(other, _)| {
            (&other.role, &other.label) == (&element.role, &element.label)
                && !other.label.is_empty()
        });

        if !element.label.is_empty() {
            line += &format!(" \"{}\"", shortened(&element.label));
        }

        if !element.id.is_empty() && (element.label.is_empty() || twins.count() > 1) {
            line += &format!(" #{}", element.id);
        }

        if !element.value.is_empty() {
            line += &format!(" = \"{}\"", shortened(&element.value));
        }

        if element.is_selected {
            line += " (selected)";
        }

        if !element.is_enabled {
            line += " (disabled)";
        }

        format!("{line} {:.0},{:.0}", at.x, at.y)
    }

    pub fn shows(&self, text: &str) -> bool {
        let wanted = text.trim().to_lowercase();
        let mut names = self
            .shown()
            .flat_map(|(element, _)| [&element.label, &element.value]);

        self.app.to_lowercase() == wanted || names.any(|name| name.to_lowercase().contains(&wanted))
    }

    pub fn find(&self, target: &str) -> io::Result<(String, Point)> {
        let target = target.trim();
        let wanted = target.to_lowercase();

        if target.is_empty() {
            return Err(io::Error::other("tap needs a name or a position"));
        }

        let matches: [&dyn Fn(&Element) -> bool; 5] = [
            &|element| !element.id.is_empty() && target.strip_prefix('#') == Some(&element.id),
            &|element| element.name() == target,
            &|element| element.value == target,
            &|element| element.name().to_lowercase() == wanted,
            &|element| element.name().to_lowercase().contains(&wanted),
        ];

        let found = matches.iter().map(|is_match| self.matching(is_match));
        let found = found.into_iter().find(|found| !found.is_empty());

        match found.as_deref() {
            None => Err(io::Error::other(format!(
                "nothing on the screen is called {target}, `rxb sim ui` shows what is"
            ))),
            Some([(element, _)]) if !element.is_enabled => {
                Err(io::Error::other(format!("{} is disabled", element.name())))
            }
            Some([(element, at)]) => Ok((self.line(element, *at), *at)),
            Some(several) => Err(self.several_error(target, several)),
        }
    }

    fn matching(&self, is_match: &dyn Fn(&Element) -> bool) -> Vec<(&Element, Point)> {
        let found: Vec<_> = self
            .shown()
            .filter(|(element, _)| is_match(element))
            .collect();
        let active = found.iter().filter(|(element, _)| !element.is_passive());
        let active: Vec<_> = active.copied().collect();

        if active.is_empty() { found } else { active }
    }

    fn several_error(&self, target: &str, found: &[(&Element, Point)]) -> io::Error {
        let lines = found
            .iter()
            .map(|(element, at)| format!("\n  {}", self.line(element, *at)));
        let lines: String = lines.collect();

        io::Error::other(format!(
            "several are called {target}, tap one by its position:{lines}"
        ))
    }
}

impl fmt::Display for Reading {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let (width, height) = self.size;
        let app = match self.app.trim() {
            "" => "no app",
            app => app,
        };

        writeln!(formatter, "{app} {width:.0}x{height:.0}")?;

        if self.shown().next().is_none() {
            writeln!(formatter, "nothing to read here, take a screenshot")?;
        }

        for (element, at) in self.shown() {
            writeln!(formatter, "{}", self.line(element, at))?;
        }

        Ok(())
    }
}

fn shortened(text: &str) -> String {
    let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");

    if let Some((end, _)) = words.char_indices().nth(NAME_MAX) {
        words.truncate(end);
        words.push('…');
    }

    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(role: &str, label: &str, y: f64) -> Element {
        Element {
            depth: 1,
            role: role.to_owned(),
            label: label.to_owned(),
            value: String::new(),
            id: String::new(),

            area: Rect {
                x: 10.0,
                y,
                width: 100.0,
                height: 40.0,
            },
            tap_at: Point {
                x: 60.0,
                y: y + 20.0,
            },
            is_enabled: true,
            is_selected: false,
        }
    }

    fn reading(elements: Vec<Element>) -> Reading {
        Reading {
            app: "Mail".to_owned(),
            size: (400.0, 800.0),
            elements,
        }
    }

    #[test]
    fn a_reading_is_one_line_per_element() {
        let mut field = element("field", "", 100.0);
        field.value = "Search".to_owned();
        field.id = "search".to_owned();

        let mut send = element("button", "Send\nnow", 200.0);
        send.is_enabled = false;
        send.id = "send".to_owned();

        let mut inbox = element("button", "Inbox", 780.0);
        inbox.is_selected = true;

        let reading = reading(vec![
            field,
            send,
            inbox,
            element("group", "", 300.0),
            element("text", "Far below", 900.0),
        ]);

        assert_eq!(
            reading.to_string(),
            "Mail 400x800\n\
             field #search = \"Search\" 60,120\n\
             button \"Send now\" (disabled) 60,220\n\
             button \"Inbox\" (selected) 60,790\n"
        );
    }

    #[test]
    fn a_covered_element_is_tapped_beside_the_cover() {
        let mut bar = element("field", "Search", 110.0);
        bar.area.height = 20.0;

        let mut reading = reading(vec![
            element("button", "Row", 100.0),
            bar,
            element("text", "Hint", 100.0),
        ]);
        assert_eq!(reading.find("Row").unwrap().1, Point { x: 60.0, y: 130.0 });

        reading.elements[1].area = reading.elements[0].area;
        assert_eq!(reading.find("Row").unwrap().1, Point { x: 60.0, y: 120.0 });
    }

    #[test]
    fn a_switch_is_tapped_where_ios_says() {
        let mut grid = element("switch", "Grid", 100.0);
        grid.tap_at = Point { x: 95.0, y: 115.0 };
        let mut reading = reading(vec![grid]);
        assert_eq!(reading.find("Grid").unwrap().1, Point { x: 95.0, y: 115.0 });

        reading.elements[0].tap_at = Point { x: 0.0, y: 800.0 };
        assert_eq!(reading.find("Grid").unwrap().1, Point { x: 60.0, y: 120.0 });
    }

    #[test]
    fn an_alert_turns_with_the_phone() {
        let mut reading = reading(vec![element("button", "Allow", 100.0)]);
        reading.turn(Turn::Left);

        assert_eq!(reading.size, (800.0, 400.0));
        assert_eq!(
            reading.find("Allow").unwrap().1,
            Point { x: 120.0, y: 340.0 }
        );
    }

    #[test]
    fn a_name_is_matched_from_exact_to_loose() {
        let mut save = element("button", "Save draft", 300.0);
        save.id = "save".to_owned();

        let reading = reading(vec![
            element("heading", "Send", 0.0),
            element("button", "Send", 100.0),
            element("button", "Send later", 200.0),
            save,
        ]);
        let found = |target| reading.find(target).unwrap().1.y;

        assert_eq!(found("Send"), 120.0);
        assert_eq!(found("send"), 120.0);
        assert_eq!(found("LATER"), 220.0);
        assert_eq!(found("#save"), 320.0);
        assert!(reading.find("#").is_err());

        assert!(reading.shows("mail") && reading.shows("later"));
        assert!(!reading.shows("Calendar"));
    }

    #[test]
    fn a_name_that_does_not_fit_one_element_says_why() {
        let mut closed = element("button", "Closed", 500.0);
        closed.is_enabled = false;
        let mut twin = element("button", "Edit", 200.0);
        twin.id = "second".to_owned();

        let reading = reading(vec![element("button", "Edit", 100.0), twin, closed]);
        let error = |target| reading.find(target).unwrap_err().to_string();

        assert_eq!(
            error("Edit"),
            "several are called Edit, tap one by its position:\n  \
             button \"Edit\" 60,120\n  button \"Edit\" #second 60,220"
        );
        assert_eq!(error("Closed"), "Closed is disabled");
        assert_eq!(error(" "), "tap needs a name or a position");
        assert_eq!(
            error("Nope"),
            "nothing on the screen is called Nope, `rxb sim ui` shows what is"
        );
    }

    #[test]
    fn only_an_empty_group_is_looked_into() {
        let mut child = element("button", "Row", 300.0);
        child.depth = 2;

        let reading = reading(vec![
            element("group", "Sidebar", 100.0),
            element("group", "List", 300.0),
            child,
        ]);

        assert_eq!(
            reading.empty_group_points(0),
            [(32.0, 110.0), (76.0, 110.0), (32.0, 130.0), (76.0, 130.0)]
                .map(|(x, y)| Point { x, y })
        );
        assert!(reading.empty_group_points(1).is_empty());
        assert!(reading.empty_group_points(2).is_empty());

        let at = Point { x: 32.0, y: 110.0 };
        assert!(reading.is_missing(&element("button", "New", 100.0), at));
        assert!(!reading.is_missing(&element("button", "New", 200.0), at));
        assert!(!reading.is_missing(&element("group", "Sidebar", 100.0), at));
    }

    #[test]
    fn an_empty_screen_says_so() {
        assert_eq!(
            reading(Vec::new()).to_string(),
            "Mail 400x800\nnothing to read here, take a screenshot\n"
        );
    }

    #[test]
    fn a_long_text_is_cut() {
        assert_eq!(shortened("a  b\nc"), "a b c");
        assert_eq!(shortened(&"é".repeat(501)), format!("{}…", "é".repeat(500)));
    }
}
