//! `{x:spec}` in the interpreter, as the runtime's `lugha_rt_fmt_int`,
//! `lugha_rt_fmt_float` and `lugha_rt_pad` write it: numbers align right
//! unless told otherwise and everything else left; `0` pads a number with
//! zeros after its sign and prefix, unless an alignment is given; widths
//! count characters.

use super::Ty;
use super::interp::{Stop, Value};
use super::interp_heap::Heap;
use super::interp_text::float_text;
use crate::format::{self, Align, Kind};

/// `value`, of type `ty` (an integer, a float, or a string's text),
/// written by the specifier `spec`.
pub(super) fn format(heap: &Heap, value: &Value, ty: &Ty, spec: &str) -> Result<String, Stop> {
    let spec = format::parse(spec).map_err(|e| Stop::Bug(format!("a bad specifier: {e}")))?;
    let numeric = matches!(ty, Ty::Int(_) | Ty::Float(_));
    let align = match spec.align {
        Some(align) => align,
        None if numeric => Align::Right,
        None => Align::Left,
    };
    let zero = spec.zero && spec.align.is_none();
    let width = spec.width as usize;
    let text = match (ty, value) {
        (Ty::Int(int), Value::Int(n)) => {
            let bits = u32::from(int.bits);
            let mask = if bits >= 64 {
                u64::MAX
            } else {
                (1u64 << bits) - 1
            };
            // Two's complement at the type's width for the other bases.
            let u = (*n as i64 as u64) & mask;
            let prefix = match (spec.alternate, spec.kind) {
                (true, Some(Kind::Binary)) => "0b",
                (true, Some(Kind::Octal)) => "0o",
                (true, Some(_)) => "0x",
                _ => "",
            };
            match spec.kind {
                None if int.signed => n.to_string(),
                None => u.to_string(),
                Some(Kind::Hex) => format!("{prefix}{u:x}"),
                Some(Kind::UpperHex) => format!("{prefix}{u:X}"),
                Some(Kind::Binary) => format!("{prefix}{u:b}"),
                Some(Kind::Octal) => format!("{prefix}{u:o}"),
            }
        }
        (Ty::Float(_), Value::Float(x, float)) => match spec.precision {
            None => float_text(*x, *float),
            Some(p) => fixed(*x, p as usize),
        },
        (_, value) => heap.text(value)?.to_string(),
    };
    if numeric && zero {
        return Ok(zero_padded(&text, spec.fill, align, width));
    }
    Ok(padded(&text, spec.fill, align, width))
}

/// `x` with `p` decimals, as C's `%.*f` writes it: rounded to nearest,
/// ties to even on the exact binary value, and `inf`, `-inf`, `nan` or
/// `-nan` for the rest.
/// An `f32` is widened to `f64` first, exactly, as C's varargs do.
fn fixed(x: f64, p: usize) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan" } else { "nan" }.to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    format!("{x:.p$}")
}

/// `text` padded with `fill` to `width` characters, never cut; a centred
/// gap's odd character goes right.
fn padded(text: &str, fill: char, align: Align, width: usize) -> String {
    let chars = text.chars().count();
    let gap = width.saturating_sub(chars);
    let left = match align {
        Align::Left => 0,
        Align::Right => gap,
        Align::Centre => gap / 2,
    };
    let fills = |n: usize| std::iter::repeat_n(fill, n).collect::<String>();
    format!("{}{text}{}", fills(left), fills(gap - left))
}

/// A number's text with zeros after its sign and `0x`-style prefix, up to
/// `width`; when already as wide, padded like any text.
fn zero_padded(text: &str, fill: char, align: Align, width: usize) -> String {
    if text.len() >= width {
        return padded(text, fill, align, width);
    }
    let bytes = text.as_bytes();
    let mut lead = usize::from(bytes.first() == Some(&b'-'));
    if bytes.get(lead) == Some(&b'0') && matches!(bytes.get(lead + 1), Some(b'x' | b'b' | b'o')) {
        lead += 2;
    }
    let zeros = "0".repeat(width - text.len());
    format!("{}{zeros}{}", &text[..lead], &text[lead..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_counts_characters_and_centres_with_the_odd_one_right() {
        assert_eq!(padded("Zoë", ' ', Align::Left, 6), "Zoë   ");
        assert_eq!(padded("ab", '*', Align::Centre, 5), "*ab**");
        assert_eq!(padded("toolong", ' ', Align::Right, 3), "toolong");
    }

    #[test]
    fn zeros_go_after_the_sign_and_prefix() {
        assert_eq!(zero_padded("-42", ' ', Align::Right, 5), "-0042");
        assert_eq!(zero_padded("0xff", ' ', Align::Right, 6), "0x00ff");
    }

    #[test]
    fn fixed_decimals_write_what_c_writes() {
        assert_eq!(fixed(1.23456, 2), "1.23");
        assert_eq!(fixed(2.5, 0), "2");
        assert_eq!(fixed(f64::NEG_INFINITY, 2), "-inf");
    }
}
