use crate::common::shape::{Point, Rect};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    #[default]
    Upright,
    Left,
    Down,
    Right,
}

impl Turn {
    pub fn is_sideways(self) -> bool {
        matches!(self, Turn::Left | Turn::Right)
    }

    pub fn size<T>(self, (width, height): (T, T)) -> (T, T) {
        if self.is_sideways() {
            (height, width)
        } else {
            (width, height)
        }
    }

    pub fn move_on_phone(self, right: f64, down: f64) -> (f64, f64) {
        match self {
            Turn::Upright => (right, down),
            Turn::Left => (-down, right),
            Turn::Down => (-right, -down),
            Turn::Right => (down, -right),
        }
    }

    pub fn point_on_phone(self, at: Point, window: (f64, f64)) -> Point {
        let (x, y) = match self {
            Turn::Upright => (at.x, at.y),
            Turn::Left => (window.1 - at.y, at.x),
            Turn::Down => (window.0 - at.x, window.1 - at.y),
            Turn::Right => (at.y, window.0 - at.x),
        };

        Point { x, y }
    }

    pub fn rect_on_phone(self, rect: Rect, window: (f64, f64)) -> Rect {
        let (width, height) = self.size((rect.width, rect.height));
        let (right, bottom) = (
            window.0 - rect.x - rect.width,
            window.1 - rect.y - rect.height,
        );

        let (x, y) = match self {
            Turn::Upright => (rect.x, rect.y),
            Turn::Left => (bottom, rect.x),
            Turn::Down => (right, bottom),
            Turn::Right => (rect.y, right),
        };

        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn rect_in_window(self, rect: Rect, window: (f64, f64)) -> Rect {
        self.back().rect_on_phone(rect, self.size(window))
    }

    pub fn back(self) -> Turn {
        match self {
            Turn::Left => Turn::Right,
            Turn::Right => Turn::Left,
            turn => turn,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURNS: [Turn; 4] = [Turn::Upright, Turn::Left, Turn::Down, Turn::Right];
    const WINDOW: (f64, f64) = (300.0, 200.0);

    #[test]
    fn the_top_of_the_phone_points_where_it_is_turned() {
        let top = |turn: Turn| {
            let (width, _) = turn.size(WINDOW);
            let corner = Rect {
                x: 0.0,
                y: 0.0,
                width: width / 2.0,
                height: 10.0,
            };
            let place = turn.rect_in_window(corner, WINDOW);

            (place.x, place.y, place.width, place.height)
        };

        assert_eq!(top(Turn::Upright), (0.0, 0.0, 150.0, 10.0));
        assert_eq!(top(Turn::Left), (0.0, 100.0, 10.0, 100.0));
        assert_eq!(top(Turn::Down), (150.0, 190.0, 150.0, 10.0));
        assert_eq!(top(Turn::Right), (290.0, 0.0, 10.0, 100.0));
    }

    #[test]
    fn a_place_goes_to_the_phone_and_back() {
        let place = Rect {
            x: 20.0,
            y: 30.0,
            width: 50.0,
            height: 70.0,
        };

        for turn in TURNS {
            let on_phone = turn.rect_on_phone(place, WINDOW);
            assert_eq!(turn.rect_in_window(on_phone, WINDOW), place);

            let inside = turn.point_on_phone(Point { x: 21.0, y: 31.0 }, WINDOW);
            assert!(on_phone.has(inside.x, inside.y), "{turn:?}");
            assert_eq!(
                turn.back().point_on_phone(inside, turn.size(WINDOW)),
                Point { x: 21.0, y: 31.0 }
            );
        }
    }

    #[test]
    fn a_move_turns_with_the_phone() {
        let from = Point { x: 50.0, y: 60.0 };
        let to = Point { x: 57.0, y: 63.0 };

        for turn in TURNS {
            let start = turn.point_on_phone(from, WINDOW);
            let end = turn.point_on_phone(to, WINDOW);

            assert_eq!(
                turn.move_on_phone(7.0, 3.0),
                (end.x - start.x, end.y - start.y)
            );
        }
    }
}
