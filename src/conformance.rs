//! Conformance checks for any [`crate::SpectrumSource`].
//!
//! This module hosts a small invariant suite that every vendor crate runs
//! in its integration tests against a real fixture. It is *not* a
//! validator for arbitrary mzML files; it operates on the in-memory
//! `SpectrumRecord` stream so failures pinpoint the parser, not the
//! writer.
//!
//! Invariants checked (per spectrum unless noted):
//!
//! 1. `mz.len() == intensity.len()`. Empty spectra are allowed because
//!    sparse PASEF / SRM frames can legitimately yield zero peaks within
//!    a scan range, but an empty spectrum must carry a
//!    [`WarningKind::EmptySpectrum`] warning
//!    ([`ConformanceError::EmptySpectrum`]) and declare no base peak and no
//!    m/z range ([`ConformanceError::DeclaredOnEmptySpectrum`]): it has no
//!    peak to be the base peak and no observed range.
//! 2. `inv_mobility_per_peak`, when present, has the same length as `mz`.
//! 3. `total_ion_current`, when provided by the parser, equals
//!    `sum(intensity)` within a relative tolerance, unless the record's
//!    `summary_basis` is [`SummaryBasis::Instrument`] and the value is not
//!    negative.
//! 4. `base_peak_intensity`, when provided, equals the maximum of
//!    `intensity` within tolerance, with the same exception.
//! 5. MS2+ spectra carry a [`crate::PrecursorInfo`] with at least one of
//!    `target_mz`, `selected_mz`, or `precursor_native_id` populated.
//! 6. Retention time is non-decreasing within the spectrum stream of one
//!    function / acquisition. The check is per native-ID prefix so
//!    interleaved Waters functions or Bruker MS1/MS2 frames are not
//!    flagged.
//! 7. The first spectrum's `index` is 0 and indices are strictly
//!    increasing.
//! 8. ([`assert_source_invariants`] only) every check in
//!    [`RunMetadata::unstated`](crate::RunMetadata::unstated) is one Core
//!    honours ([`ConformanceError::UnhonouredDeclaration`]).
//!
//! On failure each check emits a [`ConformanceError`] with the offending
//! `native_id` so the operator can jump straight to the problem.

use std::collections::HashMap;

use crate::enums::SummaryBasis;
use crate::source::SpectrumSource;
use crate::types::SpectrumRecord;
use crate::warning::WarningKind;

/// Relative tolerance applied to TIC / base-peak floating-point checks.
const FLOAT_REL_TOL: f64 = 1e-4;

/// Failure modes detected by [`assert_source_invariants`].
///
/// The enum and each variant are `#[non_exhaustive]`; match with `{ .. }`
/// patterns and a wildcard arm. Field names say what they hold: the
/// offending spectrum's `native_id`, the value the parser declared, and the
/// value computed from the arrays.
#[derive(Debug)]
#[non_exhaustive]
#[allow(missing_docs)]
pub enum ConformanceError {
    /// The source yielded `Err` instead of a spectrum. `position` is the
    /// zero-based position in the stream.
    #[non_exhaustive]
    Source {
        position: usize,
        error: crate::Error,
    },
    /// `mz` / `intensity` arrays have mismatched lengths.
    #[non_exhaustive]
    PeakArrayLengthMismatch {
        native_id: String,
        mz_len: usize,
        intensity_len: usize,
    },
    /// `inv_mobility_per_peak.len()` did not match `mz.len()`.
    #[non_exhaustive]
    MobilityArrayLengthMismatch {
        native_id: String,
        mz_len: usize,
        mobility_len: usize,
    },
    /// `total_ion_current` did not match `sum(intensity)` within tolerance.
    #[non_exhaustive]
    TicMismatch {
        native_id: String,
        declared: f64,
        computed: f64,
    },
    /// `base_peak_intensity` did not match `max(intensity)` within tolerance.
    #[non_exhaustive]
    BasePeakIntensityMismatch {
        native_id: String,
        declared: f64,
        computed: f64,
    },
    /// MS2+ spectrum was missing precursor info.
    #[non_exhaustive]
    MissingPrecursor { native_id: String, ms_level: u32 },
    /// Retention time went backwards within one acquisition stream.
    #[non_exhaustive]
    RetentionTimeNonMonotonic {
        prefix: String,
        previous: f64,
        current: f64,
        native_id: String,
    },
    /// Spectrum index sequence was not strictly increasing or did not start at 0.
    #[non_exhaustive]
    IndexSequence {
        native_id: String,
        previous: Option<usize>,
        current: usize,
    },
    /// The spectrum has no peaks and does not carry
    /// [`WarningKind::EmptySpectrum`].
    #[non_exhaustive]
    EmptySpectrum { native_id: String },
    /// The spectrum has no peaks but declares a base peak or an m/z range.
    /// `field` is the declared field (`base_peak_mz`, `base_peak_intensity`,
    /// `low_mz` or `high_mz`).
    #[non_exhaustive]
    DeclaredOnEmptySpectrum {
        native_id: String,
        field: &'static str,
    },
    /// The record fails [`SpectrumRecord::validate`] (non-finite values,
    /// unsorted m/z, invalid scan windows, ...).
    #[non_exhaustive]
    InvalidRecord {
        native_id: String,
        problem: crate::RecordProblem,
    },
    /// Two spectra share a native id.
    #[non_exhaustive]
    DuplicateNativeId { native_id: String },
    /// [`RunMetadata::unstated`](crate::RunMetadata::unstated) names a check
    /// that Core does not honour there, so the declaration has no effect.
    /// Only `unknown_scan_mode` and `unknown_collision_energy_unit` can be
    /// declared.
    #[non_exhaustive]
    UnhonouredDeclaration { check: crate::Check },
}

impl std::fmt::Display for ConformanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Source { position, error } => {
                write!(f, "source error at stream position {position}: {error}")
            }
            Self::PeakArrayLengthMismatch {
                native_id,
                mz_len,
                intensity_len,
            } => write!(
                f,
                "{native_id}: mz.len()={mz_len} != intensity.len()={intensity_len}"
            ),
            Self::MobilityArrayLengthMismatch {
                native_id,
                mz_len,
                mobility_len,
            } => write!(
                f,
                "{native_id}: inv_mobility_per_peak.len()={mobility_len} != mz.len()={mz_len}"
            ),
            Self::TicMismatch {
                native_id,
                declared,
                computed,
            } => {
                write!(
                    f,
                    "{native_id}: declared TIC {declared} != computed {computed}"
                )
            }
            Self::BasePeakIntensityMismatch {
                native_id,
                declared,
                computed,
            } => write!(
                f,
                "{native_id}: declared base-peak intensity {declared} != max(intensity) {computed}"
            ),
            Self::MissingPrecursor {
                native_id,
                ms_level,
            } => write!(f, "{native_id}: ms_level={ms_level} but no precursor info"),
            Self::RetentionTimeNonMonotonic {
                prefix,
                previous,
                current,
                native_id,
            } => write!(
                f,
                "{native_id}: RT regressed in stream '{prefix}' ({previous} -> {current})"
            ),
            Self::IndexSequence {
                native_id,
                previous,
                current,
            } => write!(
                f,
                "{native_id}: index sequence broken (prev={previous:?}, current={current})"
            ),
            Self::EmptySpectrum { native_id } => write!(
                f,
                "{native_id}: no peaks and no `empty_spectrum` warning on the record"
            ),
            Self::DeclaredOnEmptySpectrum { native_id, field } => write!(
                f,
                "{native_id}: no peaks but {field} is declared; an empty spectrum has no base peak or m/z range"
            ),
            Self::InvalidRecord { native_id, problem } => write!(f, "{native_id}: {problem}"),
            Self::DuplicateNativeId { native_id } => {
                write!(f, "{native_id}: native id used by more than one spectrum")
            }
            Self::UnhonouredDeclaration { check } => write!(
                f,
                "run metadata declares `{check}` as unstated, which has no effect; \
                 only `unknown_scan_mode` and `unknown_collision_energy_unit` can be declared"
            ),
        }
    }
}

impl std::error::Error for ConformanceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Source { error, .. } => Some(error),
            _ => None,
        }
    }
}

fn rel_close(a: f64, b: f64, tol: f64) -> bool {
    let scale = a.abs().max(b.abs()).max(1.0);
    (a - b).abs() <= tol * scale
}

/// Per-native-ID-prefix key used to scope retention-time monotonicity.
///
/// We split on the first whitespace and strip any trailing `scan=...`
/// token so that mzML native IDs like `function=2 process=0 scan=17`,
/// `frame=12 scan=8`, and `controllerType=0 controllerNumber=1 scan=42`
/// each group correctly.
fn rt_stream_key(native_id: &str) -> String {
    native_id
        .split_whitespace()
        .filter(|tok| !tok.starts_with("scan="))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run the invariant suite against a borrowed source. Returns the first
/// failure encountered, or `Ok(spectrum_count)` if every spectrum passed.
///
/// The source is iterated to completion on success; on failure iteration
/// stops at the offending spectrum. An `Err` item from the source fails the
/// check as [`ConformanceError::Source`].
pub fn assert_source_invariants<S: SpectrumSource + ?Sized>(
    src: &mut S,
) -> Result<usize, ConformanceError> {
    // The run's declared time axis decides whether retention time is
    // expected on every spectrum or on none.
    let meta = src.run_metadata();
    if let Some(check) = meta
        .unstated
        .iter()
        .find(|c| !crate::leniency::is_declared(&meta, c))
    {
        return Err(ConformanceError::UnhonouredDeclaration {
            check: check.clone(),
        });
    }
    let expects_rt = matches!(meta.time_axis, crate::TimeAxis::Retention);
    check_stream(
        src.iter_spectra().enumerate().map(|(position, item)| {
            item.map_err(|error| ConformanceError::Source { position, error })
        }),
        Some(expects_rt),
    )
}

/// Run the invariant suite against any iterator yielding already-decoded
/// spectra, e.g. records read back from an mzML file.
pub fn assert_iter_invariants<I: IntoIterator<Item = SpectrumRecord>>(
    iter: I,
) -> Result<usize, ConformanceError> {
    // No run metadata here: the first spectrum decides, the rest must agree.
    check_stream(iter.into_iter().map(Ok), None)
}

fn check_stream(
    iter: impl Iterator<Item = Result<SpectrumRecord, ConformanceError>>,
    mut expects_rt: Option<bool>,
) -> Result<usize, ConformanceError> {
    let mut last_index: Option<usize> = None;
    let mut last_rt: HashMap<String, f64> = HashMap::new();
    let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut count = 0usize;
    for spectrum in iter {
        let spectrum = spectrum?;
        if !seen_ids.insert(spectrum.native_id.clone()) {
            return Err(ConformanceError::DuplicateNativeId {
                native_id: spectrum.native_id.clone(),
            });
        }
        // Retention time is present on every spectrum or on none.
        let has_rt = spectrum.retention_time_sec.is_some();
        let expected = *expects_rt.get_or_insert(has_rt);
        if has_rt != expected {
            return Err(ConformanceError::InvalidRecord {
                native_id: spectrum.native_id.clone(),
                problem: if expected {
                    crate::RecordProblem::MissingRetentionTime
                } else {
                    crate::RecordProblem::UnexpectedRetentionTime
                },
            });
        }
        check_one(&spectrum, last_index, &mut last_rt)?;
        last_index = Some(spectrum.index);
        count += 1;
    }
    Ok(count)
}

fn check_one(
    s: &SpectrumRecord,
    last_index: Option<usize>,
    last_rt: &mut HashMap<String, f64>,
) -> Result<(), ConformanceError> {
    if s.mz.len() != s.intensity.len() {
        return Err(ConformanceError::PeakArrayLengthMismatch {
            native_id: s.native_id.clone(),
            mz_len: s.mz.len(),
            intensity_len: s.intensity.len(),
        });
    }
    if let Some(mob) = &s.inv_mobility_per_peak {
        if mob.len() != s.mz.len() {
            return Err(ConformanceError::MobilityArrayLengthMismatch {
                native_id: s.native_id.clone(),
                mz_len: s.mz.len(),
                mobility_len: mob.len(),
            });
        }
    }
    s.validate()
        .map_err(|problem| ConformanceError::InvalidRecord {
            native_id: s.native_id.clone(),
            problem,
        })?;
    if s.mz.is_empty() {
        for (field, declared) in [
            ("base_peak_mz", s.base_peak_mz),
            ("base_peak_intensity", s.base_peak_intensity),
            ("low_mz", s.low_mz),
            ("high_mz", s.high_mz),
        ] {
            if declared.is_some() {
                return Err(ConformanceError::DeclaredOnEmptySpectrum {
                    native_id: s.native_id.clone(),
                    field,
                });
            }
        }
        if !s
            .warnings
            .iter()
            .any(|w| w.kind == WarningKind::EmptySpectrum)
        {
            return Err(ConformanceError::EmptySpectrum {
                native_id: s.native_id.clone(),
            });
        }
    }
    // An instrument measurement is not a claim about the arrays, so there is
    // nothing to compare it with. A negative one is still compared, and so
    // fails: no instrument measures it, so it was misread. Every other check
    // still applies.
    let compare =
        |declared: &f64| s.summary_basis != Some(SummaryBasis::Instrument) || *declared < 0.0;
    if let Some(tic) = s.total_ion_current.filter(compare) {
        let computed = s.array_tic();
        if !rel_close(tic, computed, FLOAT_REL_TOL) {
            return Err(ConformanceError::TicMismatch {
                native_id: s.native_id.clone(),
                declared: tic,
                computed,
            });
        }
    }
    if let Some(bp) = s.base_peak_intensity.filter(compare) {
        // An empty spectrum declares none (checked above), so the arrays
        // are not empty here.
        let computed = s
            .intensity
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max) as f64;
        if !rel_close(bp, computed, FLOAT_REL_TOL) {
            return Err(ConformanceError::BasePeakIntensityMismatch {
                native_id: s.native_id.clone(),
                declared: bp,
                computed,
            });
        }
    }
    if s.ms_level >= 2 {
        let has_precursor = match &s.precursor {
            Some(p) => {
                p.target_mz.is_some() || p.selected_mz.is_some() || p.precursor_native_id.is_some()
            }
            None => false,
        };
        if !has_precursor {
            return Err(ConformanceError::MissingPrecursor {
                native_id: s.native_id.clone(),
                ms_level: s.ms_level,
            });
        }
    }
    match last_index {
        None => {
            if s.index != 0 {
                return Err(ConformanceError::IndexSequence {
                    native_id: s.native_id.clone(),
                    previous: None,
                    current: s.index,
                });
            }
        }
        Some(prev) => {
            if s.index <= prev {
                return Err(ConformanceError::IndexSequence {
                    native_id: s.native_id.clone(),
                    previous: Some(prev),
                    current: s.index,
                });
            }
        }
    }
    // A source without a time axis has no order to check.
    let Some(rt) = s.retention_time_sec else {
        return Ok(());
    };
    let key = rt_stream_key(&s.native_id);
    if let Some(prev) = last_rt.get(&key).copied() {
        // Allow tiny floating-point regressions (<1 us).
        if rt + 1e-6 < prev {
            return Err(ConformanceError::RetentionTimeNonMonotonic {
                prefix: key,
                previous: prev,
                current: rt,
                native_id: s.native_id.clone(),
            });
        }
    }
    last_rt.insert(key, rt);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RunMetadata;
    use crate::{Polarity, PrecursorInfo, SpectrumRecord};

    /// Yields `Err` instead of the spectrum at position `.1`, when set.
    struct ToySource(Vec<SpectrumRecord>, Option<usize>);

    impl SpectrumSource for ToySource {
        fn run_metadata(&self) -> RunMetadata {
            RunMetadata::new(
                "toy",
                crate::CvTerm::new("MS:1000563", "Thermo RAW format"),
                crate::CvTerm::new("MS:1000768", "Thermo nativeID format"),
                crate::CvTerm::new("MS:1000483", "Thermo Fisher Scientific instrument model"),
                "test",
                "0.0",
            )
        }
        fn iter_spectra<'a>(&'a mut self) -> crate::SpectrumIter<'a> {
            let fail_at = self.1;
            Box::new(self.0.clone().into_iter().enumerate().map(move |(i, s)| {
                if Some(i) == fail_at {
                    Err(crate::Error::vendor(std::io::Error::other("bad block")))
                } else {
                    Ok(s)
                }
            }))
        }
    }

    #[test]
    fn source_error_fails_conformance() {
        let mut src = ToySource(vec![ok_spec(0, 1, 1.0), ok_spec(1, 1, 2.0)], Some(1));
        let err = assert_source_invariants(&mut src).unwrap_err();
        assert!(
            matches!(err, ConformanceError::Source { position: 1, .. }),
            "{err:?}"
        );
        assert!(std::error::Error::source(&err).is_some());
    }

    #[test]
    fn iter_invariants_accept_plain_records() {
        assert_eq!(
            assert_iter_invariants(vec![ok_spec(0, 1, 1.0), ok_spec(1, 2, 2.0)]).unwrap(),
            2
        );
    }

    fn ok_spec(index: usize, ms_level: u32, rt: f64) -> SpectrumRecord {
        let mz = vec![100.0, 200.0];
        let intensity = vec![10.0f32, 20.0];
        SpectrumRecord {
            index,
            scan_number: (index + 1) as u32,
            native_id: format!("controllerType=0 controllerNumber=1 scan={}", index + 1),
            ms_level,
            polarity: Some(Polarity::Positive),
            scan_mode: None,
            analyzer: None,
            acquisition_event_id: None,
            filter: None,
            retention_time_sec: Some(rt),
            total_ion_current: Some(30.0),
            base_peak_mz: Some(200.0),
            base_peak_intensity: Some(20.0),
            summary_basis: None,
            low_mz: Some(100.0),
            high_mz: Some(200.0),
            scan_windows: Vec::new(),
            removed_scan_window: None,
            ion_injection_time_ms: None,
            inv_mobility: None,
            faims_cv: None,
            precursor: if ms_level >= 2 {
                Some(PrecursorInfo {
                    selected_mz: Some(500.0),
                    ..Default::default()
                })
            } else {
                None
            },
            mz,
            intensity,
            inv_mobility_per_peak: None,
            warnings: Vec::new(),
            extra: Default::default(),
        }
    }

    #[test]
    fn happy_path_passes() {
        let mut src = ToySource(
            vec![ok_spec(0, 1, 1.0), ok_spec(1, 2, 2.0), ok_spec(2, 1, 3.0)],
            None,
        );
        assert_eq!(assert_source_invariants(&mut src).unwrap(), 3);
    }

    #[test]
    fn detects_tic_mismatch() {
        let mut s = ok_spec(0, 1, 1.0);
        s.total_ion_current = Some(999.0);
        let mut src = ToySource(vec![s], None);
        let err = assert_source_invariants(&mut src).unwrap_err();
        assert!(matches!(err, ConformanceError::TicMismatch { .. }));
    }

    #[test]
    fn instrument_summaries_are_not_compared_with_the_arrays() {
        let mut s = ok_spec(0, 1, 1.0);
        s.total_ion_current = Some(999.0);
        s.base_peak_intensity = Some(50.0);
        s.summary_basis = Some(SummaryBasis::Instrument);
        assert_eq!(assert_iter_invariants([s.clone()]).unwrap(), 1);

        // The same numbers fail when they claim to describe the arrays, or
        // when nothing says what they describe.
        for basis in [None, Some(SummaryBasis::Arrays)] {
            let mut s = s.clone();
            s.summary_basis = basis;
            let err = assert_iter_invariants([s.clone()]).unwrap_err();
            assert!(matches!(err, ConformanceError::TicMismatch { .. }));
            s.total_ion_current = None;
            let err = assert_iter_invariants([s]).unwrap_err();
            assert!(matches!(
                err,
                ConformanceError::BasePeakIntensityMismatch { .. }
            ));
        }

        // A negative measurement was misread, whatever it claims to describe.
        let mut negative = s.clone();
        negative.total_ion_current = Some(-999.0);
        let err = assert_iter_invariants([negative]).unwrap_err();
        assert!(matches!(err, ConformanceError::TicMismatch { .. }));
        let mut negative = s.clone();
        negative.base_peak_intensity = Some(-50.0);
        let err = assert_iter_invariants([negative]).unwrap_err();
        assert!(matches!(
            err,
            ConformanceError::BasePeakIntensityMismatch { .. }
        ));

        // Every other check still applies.
        let mut unsorted = s;
        unsorted.mz.reverse();
        assert!(assert_iter_invariants([unsorted]).is_err());
    }

    #[test]
    fn instrument_basis_does_not_excuse_an_empty_spectrum() {
        let mut s = ok_spec(0, 1, 1.0);
        s.mz.clear();
        s.intensity.clear();
        s.total_ion_current = Some(999.0);
        s.base_peak_mz = None;
        s.base_peak_intensity = None;
        s.low_mz = None;
        s.high_mz = None;
        s.summary_basis = Some(SummaryBasis::Instrument);
        let err = assert_iter_invariants([s.clone()]).unwrap_err();
        assert!(matches!(err, ConformanceError::EmptySpectrum { .. }));
        s.warnings
            .push(crate::Warning::new(WarningKind::EmptySpectrum, "no peaks"));
        assert_eq!(assert_iter_invariants([s]).unwrap(), 1);
    }

    #[test]
    fn detects_missing_precursor() {
        let mut s = ok_spec(0, 2, 1.0);
        s.precursor = None;
        let mut src = ToySource(vec![s], None);
        let err = assert_source_invariants(&mut src).unwrap_err();
        assert!(matches!(err, ConformanceError::MissingPrecursor { .. }));
    }

    #[test]
    fn detects_rt_regression_within_same_stream() {
        let s0 = ok_spec(0, 1, 5.0);
        let s1 = ok_spec(1, 1, 2.0);
        let mut src = ToySource(vec![s0, s1], None);
        let err = assert_source_invariants(&mut src).unwrap_err();
        assert!(matches!(
            err,
            ConformanceError::RetentionTimeNonMonotonic { .. }
        ));
    }

    #[test]
    fn detects_mobility_length_mismatch() {
        let mut s = ok_spec(0, 1, 1.0);
        s.inv_mobility_per_peak = Some(vec![0.5]);
        let mut src = ToySource(vec![s], None);
        let err = assert_source_invariants(&mut src).unwrap_err();
        assert!(matches!(
            err,
            ConformanceError::MobilityArrayLengthMismatch { .. }
        ));
    }

    #[test]
    fn detects_non_finite_unsorted_duplicate_and_phantom_base_peak() {
        let mut nan = ok_spec(0, 1, 1.0);
        nan.mz[0] = f64::NAN;
        let err = assert_source_invariants(&mut ToySource(vec![nan], None)).unwrap_err();
        assert!(
            matches!(err, ConformanceError::InvalidRecord { .. }),
            "{err:?}"
        );

        let mut a = ok_spec(0, 1, 1.0);
        let mut b = ok_spec(1, 1, 2.0);
        b.native_id = a.native_id.clone();
        a.total_ion_current = None;
        let err = assert_source_invariants(&mut ToySource(vec![a, b], None)).unwrap_err();
        assert!(
            matches!(err, ConformanceError::DuplicateNativeId { .. }),
            "{err:?}"
        );

        let mut a = ok_spec(0, 1, 1.0);
        a.base_peak_intensity = Some(50.0);
        let err = assert_source_invariants(&mut ToySource(vec![a], None)).unwrap_err();
        assert!(
            matches!(err, ConformanceError::BasePeakIntensityMismatch { .. }),
            "{err:?}"
        );
    }

    /// An empty MS1 spectrum with nothing declared and the flag set.
    fn empty_spec(index: usize) -> SpectrumRecord {
        let mut s = ok_spec(index, 1, 1.0 + index as f64);
        s.mz.clear();
        s.intensity.clear();
        s.total_ion_current = None;
        s.base_peak_mz = None;
        s.base_peak_intensity = None;
        s.low_mz = None;
        s.high_mz = None;
        s.warnings
            .push(crate::Warning::new(WarningKind::EmptySpectrum, "no peaks"));
        s
    }

    #[test]
    fn a_declaration_core_does_not_honour_fails_the_source_harness() {
        struct Declares(Vec<crate::Check>);
        impl SpectrumSource for Declares {
            fn run_metadata(&self) -> RunMetadata {
                ToySource(Vec::new(), None)
                    .run_metadata()
                    .with_unstated_checks(self.0.clone())
            }
            fn iter_spectra<'a>(&'a mut self) -> crate::SpectrumIter<'a> {
                Box::new(vec![Ok(ok_spec(0, 1, 1.0))].into_iter())
            }
        }
        let honoured = vec![
            crate::Check::UnknownScanMode,
            crate::Check::UnknownCollisionEnergyUnit,
        ];
        assert_eq!(
            assert_source_invariants(&mut Declares(honoured)).unwrap(),
            1
        );
        for bad in [
            crate::Check::DanglingPrecursorRef,
            crate::Check::SpectrumCountShortfall,
            crate::Check::other("x.y"),
        ] {
            let err = assert_source_invariants(&mut Declares(vec![bad.clone()])).unwrap_err();
            assert!(
                matches!(&err, ConformanceError::UnhonouredDeclaration { check } if *check == bad),
                "{err:?}"
            );
            assert!(err.to_string().contains(bad.as_str()));
        }
    }

    #[test]
    fn a_flagged_empty_spectrum_with_nothing_declared_passes() {
        let mut src = ToySource(vec![ok_spec(0, 1, 0.5), empty_spec(1)], None);
        assert_eq!(assert_source_invariants(&mut src).unwrap(), 2);
    }

    #[test]
    fn an_empty_spectrum_without_the_flag_fails() {
        let mut s = empty_spec(0);
        s.warnings.clear();
        let err = assert_source_invariants(&mut ToySource(vec![s.clone()], None)).unwrap_err();
        assert!(
            matches!(err, ConformanceError::EmptySpectrum { .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("empty_spectrum"));
        // A reader-specific warning is not the Core flag.
        s.warnings
            .push(crate::Warning::other("myreader.empty_spectrum", "no peaks"));
        assert!(matches!(
            assert_iter_invariants(vec![s]).unwrap_err(),
            ConformanceError::EmptySpectrum { .. }
        ));
    }

    #[test]
    fn an_empty_spectrum_declaring_a_base_peak_or_range_fails() {
        type Set = fn(&mut SpectrumRecord);
        let cases: [(&str, Set); 4] = [
            ("base_peak_mz", |s| s.base_peak_mz = Some(0.0)),
            ("base_peak_intensity", |s| s.base_peak_intensity = Some(0.0)),
            ("low_mz", |s| s.low_mz = Some(0.0)),
            ("high_mz", |s| s.high_mz = Some(0.0)),
        ];
        for (field, set) in cases {
            let mut s = empty_spec(0);
            set(&mut s);
            let err = assert_source_invariants(&mut ToySource(vec![s], None)).unwrap_err();
            assert!(
                matches!(
                    err,
                    ConformanceError::DeclaredOnEmptySpectrum { field: f, .. } if f == field
                ),
                "{field}: {err:?}"
            );
            assert!(err.to_string().contains(field));
        }
    }

    #[test]
    fn retention_time_is_on_every_spectrum_or_none() {
        // A reader that forgot to set it on one spectrum.
        let mut forgot = vec![ok_spec(0, 1, 1.0), ok_spec(1, 1, 2.0)];
        forgot[1].retention_time_sec = None;
        let err = assert_source_invariants(&mut ToySource(forgot.clone(), None)).unwrap_err();
        assert!(
            matches!(
                err,
                ConformanceError::InvalidRecord {
                    problem: crate::RecordProblem::MissingRetentionTime,
                    ..
                }
            ),
            "{err:?}"
        );
        // ... or on all of them: a run that declares a time axis fails.
        let mut none = vec![ok_spec(0, 1, 1.0), ok_spec(1, 1, 2.0)];
        for s in &mut none {
            s.retention_time_sec = None;
        }
        let err = assert_source_invariants(&mut ToySource(none.clone(), None)).unwrap_err();
        assert!(
            matches!(err, ConformanceError::InvalidRecord { .. }),
            "{err:?}"
        );
        // Without run metadata the first spectrum decides: all-absent passes.
        assert_eq!(assert_iter_invariants(none).unwrap(), 2);
        assert!(assert_iter_invariants(forgot).is_err());
    }
}
