//! `Secret<T>`: a value that is zeroized on drop and never printed (plan §2.1 Rules, 028 S1).
//!
//! - `Debug` prints `Secret([redacted])`, never the inner value.
//! - There is no `Display` and no `Clone`: a secret cannot reach a format string by
//!   accident, and no second copy outlives the first.
//! - `Drop` zeroizes the inner value.
//!
//! Limits (zeroize's own docs): copies made by a reallocation or by a move are not
//! covered. Callers size secret buffers up front and never grow them.
//!
//! ```compile_fail
//! // No Display: a secret never lands in a format string.
//! let s = hw_core::secret::Secret::new(String::from("x"));
//! let _ = format!("{s}");
//! ```
//!
//! ```compile_fail
//! // No Clone.
//! let s = hw_core::secret::Secret::new(String::from("x"));
//! let _t = s.clone();
//! ```

/// The zeroize trait, for types that hold secrets in their own shape (037: the ordered
/// JSON tree of a credential file). Re-exported so no other crate needs a zeroize edge.
pub use zeroize::Zeroize;

/// A zeroize-on-drop wrapper with a redacted `Debug` and no `Display` or `Clone`.
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Secret<T> {
    /// Wraps `value`.
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// The inner value, for the one place that must use it. Never clone it.
    pub fn expose(&self) -> &T {
        &self.0
    }

    /// The inner value, mutable (to fill a pre-sized buffer).
    pub fn expose_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> std::fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;
    use std::cell::Cell;
    use std::rc::Rc;
    use zeroize::Zeroize;

    const FIXTURE: &str = "fixture-inner-value-7f3a";

    #[test]
    fn debug_never_shows_the_inner_bytes() {
        let s = Secret::new(String::from(FIXTURE));
        for text in [format!("{s:?}"), format!("{s:#?}")] {
            assert_eq!(text, "Secret([redacted])");
            assert!(!text.contains(FIXTURE));
        }
        let b = Secret::new(FIXTURE.as_bytes().to_vec());
        let text = format!("{b:?}");
        assert!(!text.contains(FIXTURE) && !text.contains("102"), "{text}");
        // Nested in a struct that derives Debug, still redacted.
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Holder {
            token: Secret<String>,
        }
        let h = Holder {
            token: Secret::new(String::from(FIXTURE)),
        };
        assert!(!format!("{h:?}").contains(FIXTURE));
        assert_eq!(s.expose(), FIXTURE);
    }

    /// A type whose zeroize() raises a shared flag proves that Drop really zeroizes (033 L2).
    struct Probe(Rc<Cell<bool>>);
    impl Zeroize for Probe {
        fn zeroize(&mut self) {
            self.0.set(true);
        }
    }

    #[test]
    fn drop_zeroizes() {
        let flag = Rc::new(Cell::new(false));
        let s = Secret::new(Probe(Rc::clone(&flag)));
        assert!(!flag.get());
        drop(s);
        assert!(flag.get(), "Secret dropped without zeroize");
    }

    #[test]
    fn expose_mut_fills_in_place() {
        let mut s = Secret::new(vec![0u8; 4]);
        s.expose_mut().copy_from_slice(b"abcd");
        assert_eq!(s.expose().as_slice(), b"abcd");
    }
}
