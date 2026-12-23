use gpui::{Hsla, Rgba, SHADER_PARAMS};

pub(crate) fn color(color: Hsla) -> [f32; 4] {
    let Rgba { r, g, b, a } = Rgba::from(color);
    [r, g, b, a]
}

pub(crate) fn rows<const ROWS: usize>(rows: [[f32; 4]; ROWS]) -> [f32; SHADER_PARAMS] {
    const { assert!(ROWS * 4 <= SHADER_PARAMS) };
    let mut params = [0.0; SHADER_PARAMS];
    for (slot, value) in params.iter_mut().zip(rows.into_iter().flatten()) {
        *slot = value;
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_params_from_the_first_and_leave_the_rest_at_zero() {
        let params = rows([[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]]);
        assert_eq!(params[..8], [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
        assert!(params[8..].iter().all(|&value| value == 0.0));
    }
}
