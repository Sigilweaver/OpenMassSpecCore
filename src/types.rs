//! Vendor-neutral spectrum / chromatogram / run records.
//!
//! These are the canonical handshake between a vendor parser (which knows
//! how to decode its native format) and any downstream consumer (mzML
//! writer, column-store ingest, Python bindings, ...). A vendor parser
//! implements [`crate::SpectrumSource`] which yields these records; a
//! consumer takes any `SpectrumSource` without caring which vendor produced
//! it.
//!
//! Every record struct is `#[non_exhaustive]`, so fields can be added in a
//! minor release. Code outside this crate builds records with the
//! constructors and `with_*` setters (or assigns the public fields of a
//! constructed value); struct literals and `..Default::default()` only work
//! inside this crate.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::cv;
use crate::enums::{
    Activation, Analyzer, CollisionEnergyUnit, MobilityArrayKind, Polarity, ScanMode, SummaryBasis,
};
use crate::leniency::Check;
use crate::warning::Warning;

/// Generates builder setters: `KIND SETTER FIELD: TYPE`.
///
/// * `val` takes the field type as is.
/// * `into` takes `impl Into<TYPE>`.
/// * `opt` sets an `Option<TYPE>` field and takes `impl Into<Option<TYPE>>`,
///   so both `T` and `Option<T>` are accepted.
macro_rules! setters {
    ($ty:ty { $( $kind:ident $setter:ident $field:ident : $t:ty ),* $(,)? }) => {
        impl $ty {
            $( setters!(@one $kind $setter $field : $t); )*
        }
    };
    (@one val $setter:ident $field:ident : $t:ty) => {
        #[doc = concat!("Set `", stringify!($field), "`.")]
        #[must_use]
        pub fn $setter(mut self, value: $t) -> Self {
            self.$field = value;
            self
        }
    };
    (@one into $setter:ident $field:ident : $t:ty) => {
        #[doc = concat!("Set `", stringify!($field), "`.")]
        #[must_use]
        pub fn $setter(mut self, value: impl Into<$t>) -> Self {
            self.$field = value.into();
            self
        }
    };
    (@one opt $setter:ident $field:ident : $t:ty) => {
        #[doc = concat!(
            "Set `", stringify!($field), "`. Accepts a value or an `Option`."
        )]
        #[must_use]
        pub fn $setter(mut self, value: impl Into<Option<$t>>) -> Self {
            self.$field = value.into();
            self
        }
    };
}

/// A PSI-MS controlled-vocabulary term.
///
/// `accession` is a stable identifier (`MS:NNNNNNN` or `UO:NNNNNNN`); `name`
/// is the human-readable term. mzML output writes these verbatim. Both are
/// `Cow<'static, str>`: terms built from literals or from the generated
/// [`crate::cv`] constants borrow, deserialized terms own their strings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct CvTerm {
    /// Accession, e.g. `"MS:1000563"`.
    pub accession: Cow<'static, str>,
    /// Exact CV name, e.g. `"Thermo RAW format"`.
    pub name: Cow<'static, str>,
}

impl CvTerm {
    /// Build a term from an accession and its exact CV name.
    pub fn new(
        accession: impl Into<Cow<'static, str>>,
        name: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            accession: accession.into(),
            name: name.into(),
        }
    }
}

impl From<cv::Term> for CvTerm {
    fn from(term: cv::Term) -> Self {
        Self::new(term.accession(), term.name())
    }
}

/// Precursor metadata for an MS2+ spectrum.
///
/// Build with `PrecursorInfo::default()` and the `with_*` setters.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct PrecursorInfo {
    /// Isolation-window center m/z (target).
    pub target_mz: Option<f64>,
    /// Monoisotopic-resolved precursor m/z (selected ion).
    pub selected_mz: Option<f64>,
    /// Total isolation width in m/z. The mzML writer splits this into
    /// symmetric lower/upper offsets around `target_mz`.
    pub isolation_width: Option<f64>,
    /// Precursor charge state.
    pub charge: Option<i32>,
    /// Precursor intensity (when known).
    pub intensity: Option<f64>,
    /// Collision energies, each with its own unit. One entry normally;
    /// stepped or combined activation has several. An entry is one applied
    /// energy: a ramp (start, end or midpoint) is not an entry, and neither
    /// is one cell's value when the scan uses two cells. A reader that
    /// cannot state the applied energy leaves the list empty and keeps the
    /// raw values in `extra`. A `None` unit means the
    /// reader does not know it; the mzML writer then rejects the record
    /// rather than guess eV (unless `Check::UnknownCollisionEnergyUnit` is
    /// allowed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collision_energies: Vec<CollisionEnergy>,
    /// Core 3 key, rejected on input (see `removed_field!`).
    #[serde(default, rename = "collision_energy", skip_serializing)]
    pub(crate) removed_collision_energy: Option<RemovedCollisionEnergy>,
    /// Core 3 key, rejected on input (see `removed_field!`).
    #[serde(default, rename = "ce_is_nce", skip_serializing)]
    pub(crate) removed_ce_is_nce: Option<RemovedCeIsNce>,
    /// Native ID of the precursor scan when known. Vendors should populate
    /// this with the same string they will use as the `native_id` for that
    /// MS1 spectrum, so mzML `spectrumRef` lookups round-trip cleanly.
    pub precursor_native_id: Option<String>,
    /// Activation (dissociation) method.
    pub activation: Option<Activation>,
    /// Analyzer that recorded the precursor scan. Not used to choose the
    /// dissociation term.
    pub analyzer: Option<Analyzer>,
    /// Collision cross-sectional area of the selected ion, in square
    /// angstroms. Derived from ion-mobility measurements (Bruker 1/K0,
    /// Waters drift time, etc); vendors that only expose raw mobility
    /// should convert before populating this rather than leaving it for
    /// downstream consumers to guess a calibration.
    pub ccs: Option<f64>,
}

/// Declares a JSON key that Core 3 wrote and Core 4 removed. A non-null
/// value is a deserialization error that names the replacement, so old
/// records are rejected instead of silently losing the field.
macro_rules! removed_field {
    ($name:ident, $msg:expr) => {
        #[derive(Debug, Clone, PartialEq)]
        pub(crate) struct $name;

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
                Err(serde::de::Error::custom($msg))
            }
        }
    };
}
removed_field!(
    RemovedScanWindow,
    "`scan_window` was replaced by `scan_windows`, a list of {lower, upper}"
);
removed_field!(
    RemovedCollisionEnergy,
    "`collision_energy` was replaced by `collision_energies`, a list of {value, unit}"
);
removed_field!(
    RemovedCeIsNce,
    "`ce_is_nce` was replaced by the `unit` of each entry in `collision_energies`"
);

/// An instrument scan window: the m/z range acquired.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ScanWindow {
    /// Lower m/z limit.
    pub lower: f64,
    /// Upper m/z limit.
    pub upper: f64,
}

impl ScanWindow {
    /// A window from `lower` to `upper` m/z.
    pub fn new(lower: f64, upper: f64) -> Self {
        Self { lower, upper }
    }
}

/// One fully-decoded spectrum.
///
/// Retention time is stored in **seconds** (the mzML preferred unit). Vendors
/// that natively store minutes (e.g. Thermo) convert at the boundary.
///
/// `mz` is f64 and `intensity` is f32 because that is what the PSI-MS CV
/// `64-bit float` / `32-bit float` defaults are and what every downstream
/// search engine expects. Vendors that decode lower-precision arrays should
/// widen to these types.
///
/// # Example
///
/// A reader in another crate builds a record with [`SpectrumRecord::new`]
/// and the `with_*` setters:
///
/// ```
/// use openmassspec_core::{
///     Activation, Analyzer, CollisionEnergyUnit, Polarity, PrecursorInfo, ScanMode,
///     SpectrumRecord,
/// };
///
/// let precursor = PrecursorInfo::default()
///     .with_target_mz(445.12)
///     .with_selected_mz(445.1201)
///     .with_isolation_width(1.6)
///     .with_charge(2)
///     .with_collision_energy(30.0, CollisionEnergyUnit::Nce)
///     .with_activation(Activation::HCD)
///     .with_precursor_native_id("controllerType=0 controllerNumber=1 scan=41".to_string());
///
/// let rec = SpectrumRecord::new(41, 42, "controllerType=0 controllerNumber=1 scan=42")
///     .with_ms_level(2)
///     .with_polarity(Polarity::Positive)
///     .with_scan_mode(ScanMode::Centroid)
///     .with_analyzer(Analyzer::FTMS)
///     .with_retention_time_sec(12.5 * 60.0)
///     .with_faims_cv(None) // `Option<T>` values are accepted too
///     .with_precursor(precursor)
///     .with_peaks(vec![150.1, 250.2], vec![10.0, 20.0])
///     .with_extra("myreader.segment", "2");
///
/// assert_eq!(rec.ms_level, 2);
/// assert_eq!(rec.precursor.as_ref().unwrap().charge, Some(2));
/// // Public fields stay readable and assignable.
/// let mut rec = rec;
/// rec.filter = Some("FTMS + c NSI d Full ms2 445.12@hcd30.00".into());
/// ```
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct SpectrumRecord {
    /// Zero-based position in the source file. The mzML writer does not
    /// copy it to `index=`; it numbers written spectra 0, 1, 2, ... so
    /// skipped records leave no gaps.
    pub index: usize,
    /// One-based, source-stable scan number. For Bruker bundles this is a
    /// running counter assigned by the iterator (since PASEF frames produce
    /// many spectra per frame).
    pub scan_number: u32,
    /// Verbatim mzML native ID for this spectrum. Vendors populate this with
    /// the appropriate `controllerType=...`, `frame=... scan=...`, or
    /// `function=... process=... scan=...` literal.
    pub native_id: String,
    /// MS level (1 for MS1, 2 for MS2, ...).
    pub ms_level: u32,
    /// Scan polarity.
    pub polarity: Option<Polarity>,
    /// Centroid or profile.
    pub scan_mode: Option<ScanMode>,
    /// Mass analyzer that recorded this spectrum.
    pub analyzer: Option<Analyzer>,
    /// Numeric acquisition-event or grouping identifier decoded from the
    /// source file, when available.
    #[serde(default)]
    pub acquisition_event_id: Option<u32>,
    /// Thermo-style scan filter (or vendor-equivalent). Optional; populated
    /// by parsers that have a meaningful filter string.
    pub filter: Option<String>,
    /// Retention time in seconds. `None` when the source has no time axis
    /// (the writer omits the scan start time).
    pub retention_time_sec: Option<f64>,
    /// Total ion current. If `None`, the mzML writer computes it from
    /// `intensity`.
    pub total_ion_current: Option<f64>,
    /// Base-peak m/z. If `None`, the mzML writer computes it from `mz` /
    /// `intensity`.
    pub base_peak_mz: Option<f64>,
    /// Base-peak intensity. If `None`, the mzML writer computes it from
    /// `intensity`.
    pub base_peak_intensity: Option<f64>,
    /// What `total_ion_current`, `base_peak_mz` and `base_peak_intensity`
    /// describe. `None` means unknown, and the conformance harness then
    /// expects them to match the arrays, as for [`SummaryBasis::Arrays`].
    ///
    /// Set [`SummaryBasis::Instrument`] only where the source is known to
    /// state a separate measurement, for example a total stored beside a
    /// profile curve. The harness does not compare those values with the
    /// arrays, so a wrong mark hides decoding errors. Changes no output:
    /// the mzML writer and the Arrow bridge do not read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_basis: Option<SummaryBasis>,
    /// Lowest observed m/z. If `None`, the writer uses `mz.first()`.
    pub low_mz: Option<f64>,
    /// Highest observed m/z. If `None`, the writer uses `mz.last()`.
    ///
    /// On a spectrum with no peaks leave all four of `base_peak_mz`,
    /// `base_peak_intensity`, `low_mz` and `high_mz` `None`: the mzML
    /// writer and the Arrow builder ignore them there, and the conformance
    /// harness rejects them.
    pub high_mz: Option<f64>,
    /// Instrument scan windows in m/z: the acquisition ranges, which are not
    /// the observed range of the peaks. Segmented and multi-window
    /// acquisitions have several. The mzML writer emits `scanWindowList`
    /// only from this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scan_windows: Vec<ScanWindow>,
    /// Core 3 key, rejected on input (see `removed_field!`).
    #[serde(default, rename = "scan_window", skip_serializing)]
    pub(crate) removed_scan_window: Option<RemovedScanWindow>,
    /// Ion injection (accumulation) time in milliseconds.
    pub ion_injection_time_ms: Option<f64>,
    /// Mean inverse reduced ion mobility (1/K0) for the spectrum, when
    /// applicable (Bruker timsTOF, Waters TWIMS).
    pub inv_mobility: Option<f64>,
    /// FAIMS compensation voltage in volts, when the instrument has a FAIMS
    /// Pro interface and reports it per-scan (Thermo Orbitrap Fusion/Lumos/
    /// Eclipse/Ascend). `None` when not applicable or not decoded.
    pub faims_cv: Option<f64>,
    /// Precursor information for MS2+ spectra.
    pub precursor: Option<PrecursorInfo>,
    /// m/z values, ascending.
    pub mz: Vec<f64>,
    /// Intensities, parallel to `mz`.
    pub intensity: Vec<f32>,
    /// Per-peak inverse reduced ion mobility, parallel to `mz` / `intensity`,
    /// when an IMS-resolved parser opts to preserve it. Length must equal
    /// `mz.len()` when present.
    pub inv_mobility_per_peak: Option<Vec<f32>>,
    /// Warnings attached by the reader or by a lenient mode; see
    /// [`Warning`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    /// Namespaced reader-specific values. Keys use `<reader>.<field>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

impl SpectrumRecord {
    /// A record with the identifying fields set, `ms_level` 1, no peaks, and
    /// every optional field `None` (including `retention_time_sec`). Fill in the rest
    /// with the `with_*` setters or by assigning the public fields.
    pub fn new(index: usize, scan_number: u32, native_id: impl Into<String>) -> Self {
        Self {
            index,
            scan_number,
            native_id: native_id.into(),
            ms_level: 1,
            polarity: None,
            scan_mode: None,
            analyzer: None,
            acquisition_event_id: None,
            filter: None,
            retention_time_sec: None,
            total_ion_current: None,
            base_peak_mz: None,
            base_peak_intensity: None,
            summary_basis: None,
            low_mz: None,
            high_mz: None,
            scan_windows: Vec::new(),
            removed_scan_window: None,
            ion_injection_time_ms: None,
            inv_mobility: None,
            faims_cv: None,
            precursor: None,
            mz: Vec::new(),
            intensity: Vec::new(),
            inv_mobility_per_peak: None,
            warnings: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Set the `mz` and `intensity` arrays together.
    pub fn with_peaks(mut self, mz: Vec<f64>, intensity: Vec<f32>) -> Self {
        self.mz = mz;
        self.intensity = intensity;
        self
    }

    /// Insert one `extra` entry. Keys use `<reader>.<field>`.
    pub fn with_extra(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra.insert(key.into(), value.into());
        self
    }

    /// Check the record for the problems the mzML writer and the Arrow
    /// bridge reject: mismatched array lengths, non-finite numbers, an
    /// unsorted m/z array, invalid scan windows, `ms_level` 0, and charge,
    /// intensity or CCS without a selected-ion m/z. Checks that need the
    /// rest of the run (duplicate ids, precursor references, scan mode) are
    /// the writer's.
    ///
    /// # Errors
    ///
    /// The first problem found, as a [`RecordProblem`](crate::RecordProblem).
    pub fn validate(&self) -> Result<(), crate::RecordProblem> {
        crate::validate::check_spectrum(self)
    }

    /// Append one scan window (`lower` to `upper` m/z).
    pub fn with_scan_window(mut self, lower: f64, upper: f64) -> Self {
        self.scan_windows.push(ScanWindow::new(lower, upper));
        self
    }

    /// Sum of `intensity`, ignoring any declared `total_ion_current`.
    pub fn array_tic(&self) -> f64 {
        // `sum()` of no floats is -0.0, which would print as "-0".
        self.intensity.iter().fold(0.0, |acc, &v| acc + v as f64)
    }

    /// `(mz, intensity)` of the tallest point in the arrays, ignoring any
    /// declared base peak. The first maximum wins ties. `None` when the
    /// spectrum has no peaks.
    pub fn array_base_peak(&self) -> Option<(f64, f64)> {
        // `total_cmp` orders NaN above every number, so a NaN is a visible
        // maximum rather than being skipped; the writer rejects non-finite
        // values before they get here.
        let (best_idx, best) = self.intensity.iter().copied().enumerate().reduce(|a, b| {
            if b.1.total_cmp(&a.1).is_gt() {
                b
            } else {
                a
            }
        })?;
        Some((*self.mz.get(best_idx)?, best as f64))
    }

    /// Total ion current: the declared value, or [`array_tic`](Self::array_tic)
    /// when none is declared.
    pub fn effective_tic(&self) -> f64 {
        self.total_ion_current.unwrap_or_else(|| self.array_tic())
    }

    /// Base-peak `(mz, intensity)`: the declared pair, or
    /// [`array_base_peak`](Self::array_base_peak) when either half is not
    /// declared. Returns `None` when the spectrum has no peaks, even if
    /// `base_peak_mz` and `base_peak_intensity` are set: an empty spectrum
    /// has no base peak.
    pub fn effective_base_peak(&self) -> Option<(f64, f64)> {
        if self.mz.is_empty() || self.intensity.is_empty() {
            return None;
        }
        if let (Some(mz), Some(i)) = (self.base_peak_mz, self.base_peak_intensity) {
            return Some((mz, i));
        }
        self.array_base_peak()
    }

    /// `(low_mz, high_mz)`, falling back to the first/last entries in `mz`
    /// when not pre-populated. Returns `None` for an empty spectrum, even if
    /// `low_mz` and `high_mz` are set: an empty spectrum has no observed
    /// range.
    pub fn effective_mz_range(&self) -> Option<(f64, f64)> {
        if self.mz.is_empty() {
            return None;
        }
        match (self.low_mz, self.high_mz) {
            (Some(lo), Some(hi)) => Some((lo, hi)),
            _ => match (self.mz.first(), self.mz.last()) {
                (Some(&lo), Some(&hi)) => Some((lo, hi)),
                _ => None,
            },
        }
    }
}

/// A chromatogram trace (TIC, BPC, SRM/MRM transition).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ChromatogramRecord {
    /// Zero-based position in the source's chromatogram list. The mzML
    /// writer numbers written chromatograms 0, 1, 2, ... for `index=`.
    pub index: usize,
    /// mzML chromatogram `id`.
    pub id: String,
    /// e.g. `"total ion current chromatogram"`, `"basepeak chromatogram"`,
    /// `"selected reaction monitoring chromatogram"`. The writer emits
    /// `MS:1000235` (total ion current chromatogram) when `None`.
    pub chromatogram_type: Option<CvTerm>,
    /// Precursor (Q1) m/z for SRM/MRM traces.
    pub precursor_mz: Option<f64>,
    /// Product (Q3) m/z for SRM/MRM traces.
    pub product_mz: Option<f64>,
    /// Retention time in seconds.
    pub time_sec: Vec<f32>,
    /// Intensities, parallel to `time_sec`.
    pub intensity: Vec<f32>,
    /// Warnings attached by the reader or by a lenient mode; see
    /// [`Warning`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
}

impl ChromatogramRecord {
    /// Check the record for mismatched array lengths and non-finite
    /// numbers (see [`SpectrumRecord::validate`]).
    ///
    /// # Errors
    ///
    /// The first problem found, as a [`RecordProblem`](crate::RecordProblem).
    pub fn validate(&self) -> Result<(), crate::RecordProblem> {
        crate::validate::check_chromatogram(self)
    }

    /// A chromatogram with the given id and arrays and no type, precursor,
    /// or product.
    pub fn new(
        index: usize,
        id: impl Into<String>,
        time_sec: Vec<f32>,
        intensity: Vec<f32>,
    ) -> Self {
        Self {
            index,
            id: id.into(),
            chromatogram_type: None,
            precursor_mz: None,
            product_mz: None,
            time_sec,
            intensity,
            warnings: Vec::new(),
        }
    }
}

/// Whether the spectra of a run have a retention time.
///
/// A reader whose format has no time axis says so with
/// [`TimeAxis::Absent`]; otherwise every spectrum must carry
/// `retention_time_sec`, and a missing one is an error instead of a
/// silently omitted scan start time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum TimeAxis {
    /// Every spectrum has a retention time (the default).
    #[default]
    #[serde(rename = "retention_time")]
    Retention,
    /// The format has no time axis; no spectrum has a retention time.
    #[serde(rename = "absent")]
    Absent,
}

/// Run-level metadata.
///
/// Vendors construct this once per file with [`RunMetadata::new`] and the
/// `with_*` setters. The mzML writer uses it to populate
/// `<fileDescription>`, `<sourceFileList>`, `<instrumentConfigurationList>`
/// and `<softwareList>`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct RunMetadata {
    /// The source file name to put in `<sourceFile name="...">`. Typically
    /// `Path::file_name()`; for directory-based formats (Bruker `.d/`,
    /// Waters `.raw/`), the directory name. The `<run id>` is derived from
    /// it (sanitized to a valid `xs:ID`).
    pub source_file_name: String,
    /// PSI-MS CV term for the source file format, e.g.
    /// `("MS:1000563", "Thermo RAW format")`.
    pub source_file_format: CvTerm,
    /// PSI-MS CV term for the native ID format used in `native_id` fields,
    /// e.g. `("MS:1000768", "Thermo nativeID format")`.
    pub native_id_format: CvTerm,
    /// Instrument CV term. Vendors resolve this from their own model lookup.
    pub instrument: CvTerm,
    /// Serial number of the physical instrument, when the vendor's metadata
    /// exposes one. Emitted as `MS:1000529` ("instrument serial number") on
    /// the default `instrumentConfiguration`.
    pub instrument_serial_number: Option<String>,
    /// Software identifier (e.g. `"opentfraw"`). The `<software id>` is
    /// derived from it (sanitized to a valid `xs:ID`); the unmodified name
    /// is the value of the software's `MS:1000799` cvParam.
    pub software_name: String,
    /// Version of `software_name`.
    pub software_version: String,
    /// Name of the original vendor acquisition software that recorded this
    /// run (e.g. `"Xcalibur"`, `"MassHunter"`, `"Analyst"`, `"LabSolutions"`),
    /// when the vendor's own instrument-method metadata exposes one. This is
    /// distinct from `software_name`/`software_version` above, which
    /// identify the vendor-reader crate producing this mzML, not the
    /// instrument-control software that acquired the data. `None` when the
    /// vendor parser does not decode this information. Emitted as a second
    /// `<software>` entry in `<softwareList>` when present.
    pub acquisition_software_name: Option<String>,
    /// Version string for `acquisition_software_name`, when known. Ignored
    /// if `acquisition_software_name` is `None`.
    pub acquisition_software_version: Option<String>,
    /// Instrument acquisition start time (RFC 3339), when available.
    pub start_timestamp: Option<String>,
    /// Interpretation of any per-peak ion mobility array carried by the
    /// spectra in this run. `None` is treated as the Bruker convention
    /// ([`MobilityArrayKind::InverseReducedVsPerCm2`]).
    pub mobility_array_kind: Option<MobilityArrayKind>,
    /// Whether spectra have a retention time. Defaults to
    /// [`TimeAxis::Retention`]: a spectrum without one is then an error.
    #[serde(default)]
    pub time_axis: TimeAxis,
    /// Physical mass-analyzer components this instrument has, in a stable
    /// order. Static instrument configuration, not derived from scan data -
    /// vendors already resolve `instrument` from a model lookup, so this is
    /// the same kind of fixed lookup.
    ///
    /// Each entry gets its own `<instrumentConfiguration>` (in addition to
    /// the default `IC1` built from `instrument`), and any spectrum whose
    /// [`SpectrumRecord::analyzer`](crate::types::SpectrumRecord::analyzer)
    /// matches one of these gets an `instrumentConfigurationRef` pointing at
    /// it, so hybrid instruments (e.g. quad/ion-trap MS2 vs Orbitrap MS1 on
    /// a Fusion) preserve per-scan analyzer identity. When empty, every
    /// spectrum references the single default `IC1`.
    pub analyzers: Vec<Analyzer>,
    /// Checks for something the source format never states: a claim by the
    /// reader that every file of this format leaves the value out, so a
    /// missing value is the format's, not a decode failure. Only
    /// [`Check::UnknownScanMode`] (the format has no profile/centroid
    /// flag) and [`Check::UnknownCollisionEnergyUnit`] (the format gives
    /// collision energies with no unit) are honoured; other entries are
    /// ignored. For a declared check the mzML writer and
    /// [`Centroided`](crate::Centroided) behave as if the caller had
    /// allowed it, each affected record still carries its own
    /// [`Warning`], and the run gets one
    /// [`WarningKind::UnstatedBySource`](crate::WarningKind::UnstatedBySource) warning per declared check that
    /// a record needed. A check that is not declared stays strict. A reader
    /// that can read the value from the file, or that has a gap only in
    /// some files, declares nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unstated: Vec<Check>,
    /// Warnings attached by the reader or by a lenient mode; see
    /// [`Warning`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    /// Namespaced reader-specific values. Keys use `<reader>.<field>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

impl RunMetadata {
    /// Metadata with the required fields set and every optional field
    /// `None` or empty.
    pub fn new(
        source_file_name: impl Into<String>,
        source_file_format: CvTerm,
        native_id_format: CvTerm,
        instrument: CvTerm,
        software_name: impl Into<String>,
        software_version: impl Into<String>,
    ) -> Self {
        Self {
            source_file_name: source_file_name.into(),
            source_file_format,
            native_id_format,
            instrument,
            instrument_serial_number: None,
            software_name: software_name.into(),
            software_version: software_version.into(),
            acquisition_software_name: None,
            acquisition_software_version: None,
            start_timestamp: None,
            mobility_array_kind: None,
            time_axis: TimeAxis::Retention,
            analyzers: Vec::new(),
            unstated: Vec::new(),
            warnings: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Insert one `extra` entry. Keys use `<reader>.<field>`.
    pub fn with_extra(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra.insert(key.into(), value.into());
        self
    }

    /// Declare that the format never states what `check` guards (see
    /// [`unstated`](Self::unstated)). Declaring the same check twice keeps
    /// one entry.
    #[must_use]
    pub fn with_unstated(mut self, check: Check) -> Self {
        if !self.unstated.contains(&check) {
            self.unstated.push(check);
        }
        self
    }
}

setters!(SpectrumRecord {
    val with_index index: usize,
    val with_scan_number scan_number: u32,
    into with_native_id native_id: String,
    val with_ms_level ms_level: u32,
    opt with_polarity polarity: Polarity,
    opt with_scan_mode scan_mode: ScanMode,
    opt with_analyzer analyzer: Analyzer,
    opt with_acquisition_event_id acquisition_event_id: u32,
    opt with_filter filter: String,
    opt with_retention_time_sec retention_time_sec: f64,
    opt with_total_ion_current total_ion_current: f64,
    opt with_base_peak_mz base_peak_mz: f64,
    opt with_base_peak_intensity base_peak_intensity: f64,
    opt with_summary_basis summary_basis: SummaryBasis,
    opt with_low_mz low_mz: f64,
    opt with_high_mz high_mz: f64,
    val with_scan_windows scan_windows: Vec<ScanWindow>,
    opt with_ion_injection_time_ms ion_injection_time_ms: f64,
    opt with_inv_mobility inv_mobility: f64,
    opt with_faims_cv faims_cv: f64,
    opt with_precursor precursor: PrecursorInfo,
    val with_mz mz: Vec<f64>,
    val with_intensity intensity: Vec<f32>,
    opt with_inv_mobility_per_peak inv_mobility_per_peak: Vec<f32>,
    val with_extra_map extra: BTreeMap<String, String>,
});

macro_rules! push_warning {
    ($($ty:ident),+) => {$(
        impl $ty {
            /// Append one [`Warning`].
            #[must_use]
            pub fn with_warning(mut self, warning: Warning) -> Self {
                self.warnings.push(warning);
                self
            }
        }
    )+};
}
push_warning!(SpectrumRecord, ChromatogramRecord, RunMetadata);

/// One collision energy and its unit.
///
/// An entry is one applied energy, with no cell role and no ramp. A ramp
/// is not an entry: do not put its start, end or midpoint in
/// [`PrecursorInfo::collision_energies`], because that states a value the
/// instrument did not apply. Core has no field for ramps or cell roles yet.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct CollisionEnergy {
    /// The energy.
    pub value: f64,
    /// Its unit; `None` when the reader does not know.
    pub unit: Option<CollisionEnergyUnit>,
}

impl CollisionEnergy {
    /// An energy of `value` in `unit` (`None` if unknown).
    pub fn new(value: f64, unit: impl Into<Option<CollisionEnergyUnit>>) -> Self {
        Self {
            value,
            unit: unit.into(),
        }
    }
}

impl PrecursorInfo {
    /// Append one collision energy. Pass the unit the source states, or
    /// `None` when it does not say; there is no default. A `None` value
    /// (the source has no energy) appends nothing and ignores the unit.
    #[must_use]
    pub fn with_collision_energy(
        mut self,
        value: impl Into<Option<f64>>,
        unit: impl Into<Option<CollisionEnergyUnit>>,
    ) -> Self {
        if let Some(value) = value.into() {
            self.collision_energies
                .push(CollisionEnergy::new(value, unit));
        }
        self
    }
}

setters!(PrecursorInfo {
    opt with_target_mz target_mz: f64,
    opt with_selected_mz selected_mz: f64,
    opt with_isolation_width isolation_width: f64,
    opt with_charge charge: i32,
    opt with_intensity intensity: f64,
    val with_collision_energies collision_energies: Vec<CollisionEnergy>,
    opt with_precursor_native_id precursor_native_id: String,
    opt with_activation activation: Activation,
    opt with_analyzer analyzer: Analyzer,
    opt with_ccs ccs: f64,
});

setters!(ChromatogramRecord {
    val with_index index: usize,
    into with_id id: String,
    opt with_chromatogram_type chromatogram_type: CvTerm,
    opt with_precursor_mz precursor_mz: f64,
    opt with_product_mz product_mz: f64,
    val with_time_sec time_sec: Vec<f32>,
    val with_intensity intensity: Vec<f32>,
    val with_warnings warnings: Vec<Warning>,
});

setters!(RunMetadata {
    into with_source_file_name source_file_name: String,
    val with_source_file_format source_file_format: CvTerm,
    val with_native_id_format native_id_format: CvTerm,
    val with_instrument instrument: CvTerm,
    opt with_instrument_serial_number instrument_serial_number: String,
    into with_software_name software_name: String,
    into with_software_version software_version: String,
    opt with_acquisition_software_name acquisition_software_name: String,
    opt with_acquisition_software_version acquisition_software_version: String,
    opt with_start_timestamp start_timestamp: String,
    opt with_mobility_array_kind mobility_array_kind: MobilityArrayKind,
    val with_time_axis time_axis: TimeAxis,
    val with_analyzers analyzers: Vec<Analyzer>,
    val with_unstated_checks unstated: Vec<Check>,
    val with_warnings warnings: Vec<Warning>,
    val with_extra_map extra: BTreeMap<String, String>,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_summaries_ignore_declared_values() {
        let rec = SpectrumRecord::new(0, 1, "scan=1")
            .with_peaks(vec![100.0, 200.0, 300.0], vec![1.0, 5.0, 5.0])
            .with_total_ion_current(99.0)
            .with_base_peak_mz(300.0)
            .with_base_peak_intensity(42.0);
        assert_eq!(rec.array_tic(), 11.0);
        assert_eq!(rec.array_base_peak(), Some((200.0, 5.0)), "first tie");
        assert_eq!(rec.effective_tic(), 99.0);
        assert_eq!(rec.effective_base_peak(), Some((300.0, 42.0)));
        let empty = SpectrumRecord::new(0, 1, "scan=1").with_total_ion_current(99.0);
        assert_eq!(empty.array_tic(), 0.0);
        assert!(empty.array_tic().is_sign_positive());
        assert_eq!(empty.array_base_peak(), None);
    }

    #[test]
    fn summary_basis_is_optional_in_json() {
        let rec = SpectrumRecord::new(0, 1, "scan=1");
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("summary_basis"), "{json}");
        assert_eq!(serde_json::from_str::<SpectrumRecord>(&json).unwrap(), rec);
        let rec = rec.with_summary_basis(crate::SummaryBasis::Instrument);
        let json = serde_json::to_string(&rec).unwrap();
        assert!(json.contains(r#""summary_basis":"instrument""#), "{json}");
        assert_eq!(serde_json::from_str::<SpectrumRecord>(&json).unwrap(), rec);
    }

    #[test]
    fn deserialized_cv_terms_own_their_strings() {
        let json = r#"{"accession":"MS:1000563","name":"Thermo RAW format"}"#;
        let a: CvTerm = serde_json::from_str(json).unwrap();
        assert_eq!(a, CvTerm::new("MS:1000563", "Thermo RAW format"));
        assert!(matches!(a.accession, Cow::Owned(_)));
        assert!(matches!(a.name, Cow::Owned(_)));
        let generated: CvTerm = cv::PEAK_PICKING.into();
        assert!(matches!(generated.accession, Cow::Borrowed("MS:1000035")));
    }

    fn spectrum() -> SpectrumRecord {
        SpectrumRecord::new(0, 1, "scan=1")
            .with_polarity(Polarity::Positive)
            .with_scan_mode(ScanMode::Centroid)
            .with_analyzer(Analyzer::TOFMS)
            .with_acquisition_event_id(17)
            .with_retention_time_sec(1.5)
            .with_peaks(vec![100.0], vec![12.0])
            .with_extra("openszraw.event_label", "survey")
    }

    fn run_metadata() -> RunMetadata {
        RunMetadata::new(
            "test.raw",
            CvTerm::new("MS:1000563", "Thermo RAW format"),
            CvTerm::new("MS:1000768", "Thermo nativeID format"),
            CvTerm::new("MS:1001911", "Q Exactive"),
            "test-reader",
            "1.0",
        )
        .with_extra("openwraw.source_type", "ESI")
    }

    #[test]
    fn setters_accept_values_and_options() {
        let rec = SpectrumRecord::new(3, 4, "scan=4")
            .with_faims_cv(-45.0)
            .with_low_mz(None)
            .with_filter(Some("f".to_string()));
        assert_eq!(rec.faims_cv, Some(-45.0));
        assert_eq!(rec.low_mz, None);
        assert_eq!(rec.filter.as_deref(), Some("f"));
        assert_eq!(rec.ms_level, 1);
    }

    #[test]
    fn serde_round_trips_records() {
        let s = spectrum();
        let json = serde_json::to_string(&s).unwrap();
        let back: SpectrumRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.extra["openszraw.event_label"], "survey");

        let m = run_metadata();
        let json = serde_json::to_string(&m).unwrap();
        let back: RunMetadata = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);

        let c = ChromatogramRecord::new(0, "TIC", vec![0.0, 1.0], vec![2.0, 3.0])
            .with_chromatogram_type(CvTerm::from(cv::TOTAL_ION_CURRENT_CHROMATOGRAM));
        let json = serde_json::to_string(&c).unwrap();
        let back: ChromatogramRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn serde_defaults_optional_fields_when_absent() {
        let mut spectrum_json = serde_json::to_value(spectrum()).unwrap();
        let spectrum_object = spectrum_json.as_object_mut().unwrap();
        spectrum_object.remove("acquisition_event_id");
        spectrum_object.remove("extra");
        let spectrum: SpectrumRecord = serde_json::from_value(spectrum_json).unwrap();
        assert_eq!(spectrum.acquisition_event_id, None);
        assert!(spectrum.extra.is_empty());

        let mut metadata_json = serde_json::to_value(run_metadata()).unwrap();
        metadata_json.as_object_mut().unwrap().remove("extra");
        let metadata: RunMetadata = serde_json::from_value(metadata_json).unwrap();
        assert!(metadata.extra.is_empty());
    }

    #[test]
    fn an_empty_spectrum_has_no_base_peak_or_range_whatever_was_declared() {
        let empty = SpectrumRecord::new(0, 1, "scan=1")
            .with_base_peak_mz(0.0)
            .with_base_peak_intensity(0.0)
            .with_low_mz(0.0)
            .with_high_mz(0.0);
        assert_eq!(empty.effective_base_peak(), None);
        assert_eq!(empty.effective_mz_range(), None);
        // A spectrum with peaks keeps the declared values.
        let full = empty
            .clone()
            .with_peaks(vec![100.0, 200.0], vec![1.0, 2.0])
            .with_base_peak_mz(150.0)
            .with_base_peak_intensity(9.0)
            .with_low_mz(50.0)
            .with_high_mz(500.0);
        assert_eq!(full.effective_base_peak(), Some((150.0, 9.0)));
        assert_eq!(full.effective_mz_range(), Some((50.0, 500.0)));
    }

    #[test]
    fn unstated_declarations_round_trip_and_default_to_none() {
        let m = run_metadata()
            .with_unstated(Check::UnknownScanMode)
            .with_unstated(Check::UnknownScanMode)
            .with_unstated(Check::UnknownCollisionEnergyUnit);
        assert_eq!(
            m.unstated,
            vec![Check::UnknownScanMode, Check::UnknownCollisionEnergyUnit]
        );
        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(
            json["unstated"],
            serde_json::json!(["unknown_scan_mode", "unknown_collision_energy_unit"])
        );
        let back: RunMetadata = serde_json::from_value(json).unwrap();
        assert_eq!(back, m);
        // Absent when empty, and a record from before the field parses.
        let json = serde_json::to_value(run_metadata()).unwrap();
        assert!(json.get("unstated").is_none());
        let none: RunMetadata = serde_json::from_value(json).unwrap();
        assert!(none.unstated.is_empty());
        let all = run_metadata().with_unstated_checks(vec![Check::UnknownScanMode]);
        assert_eq!(all.unstated, vec![Check::UnknownScanMode]);
    }

    #[test]
    fn base_peak_is_not_hidden_by_nan_at_index_zero() {
        let rec =
            SpectrumRecord::new(0, 1, "scan=1").with_peaks(vec![100.0, 200.0], vec![f32::NAN, 5.0]);
        let (_, i) = rec.effective_base_peak().unwrap();
        assert!(i.is_nan(), "a NaN must surface, not be skipped");
    }

    #[test]
    fn core_3_json_keys_are_rejected_with_a_pointer_to_the_replacement() {
        let rec = SpectrumRecord::new(0, 1, "scan=1").with_scan_window(50.0, 500.0);
        let json = serde_json::to_value(&rec).unwrap();
        assert!(json.get("scan_window").is_none());
        assert!(json.get("scan_windows").is_some());
        let back: SpectrumRecord = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(back, rec);

        // A Core 3 record: a scan_window value is an error ...
        let mut old = json.clone();
        old["scan_window"] = serde_json::json!([50.0, 500.0]);
        let err = serde_json::from_value::<SpectrumRecord>(old).unwrap_err();
        assert!(err.to_string().contains("scan_windows"), "{err}");
        // ... but the null Core 3 wrote for "no window" is fine.
        let mut null = json;
        null["scan_window"] = serde_json::Value::Null;
        serde_json::from_value::<SpectrumRecord>(null).unwrap();

        let p = PrecursorInfo::default().with_collision_energy(30.0, CollisionEnergyUnit::Nce);
        let mut pj = serde_json::to_value(&p).unwrap();
        assert!(pj.get("ce_is_nce").is_none() && pj.get("collision_energy").is_none());
        pj["ce_is_nce"] = serde_json::json!(true);
        let err = serde_json::from_value::<PrecursorInfo>(pj.clone()).unwrap_err();
        assert!(err.to_string().contains("collision_energies"), "{err}");
        pj.as_object_mut().unwrap().remove("ce_is_nce");
        pj["collision_energy"] = serde_json::json!(30.0);
        assert!(serde_json::from_value::<PrecursorInfo>(pj).is_err());
    }
}
