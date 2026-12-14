/// Estimate each text result at 1.3 tokens per four Unicode scalars, rounded up.
pub(crate) fn tokens(chars: usize) -> usize {
    chars.saturating_mul(13).div_ceil(40)
}
