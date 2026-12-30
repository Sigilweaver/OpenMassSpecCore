# Changelog

All notable changes to `openmassspec-core` are documented here. The format
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
crate adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [4.1.0] - 2026-12-30

### Added

- `SpectrumRecord::summary_basis` and `SummaryBasis` state what a record's
  declared total and base peak describe: its own arrays, or a separate
  measurement made by the instrument. The conformance harness skips the total
  and base-peak comparison only for `SummaryBasis::Instrument`, and still
  rejects negative values there. Records that
  do not set it are checked as before, and mzML and Arrow output is unchanged.
- `SpectrumRecord::array_tic` and `array_base_peak` always calculate from the
  arrays, whatever the record declares.

### Fixed

- `SpectrumRecord::effective_tic` is `0`, not negative zero, for a spectrum
  with no peaks and no declared total. mzML could state such a total as `-0`.

### Changed

- `openmassspec-arrow` 4.0.1 requires Core 4.1. Its API and schema are
  unchanged.

## [4.0.0] - 2026-11-27

Reader authors, users of records and Python users: see
[MIGRATING-4.0.md](https://github.com/Sigilweaver/OpenMassSpecCore/blob/main/MIGRATING-4.0.md)
for before and after code.

### API breaks

- Collision energy is a list: `PrecursorInfo::collision_energies:
  Vec<CollisionEnergy>`, each with its own `Option<CollisionEnergyUnit>`
  (`None` = unknown). `collision_energy`, `ce_is_nce` and `with_ce_is_nce`
  are removed; `with_collision_energy(value, unit)` appends and has no
  default unit. Serde writes and reads the `as_str` labels of `Polarity`,
  `ScanMode`, `Analyzer`, `Activation`, `MobilityArrayKind` and
  `CollisionEnergyUnit` (`"positive"`, `"tof"`, ...), not the Rust variant
  names, so Core 3 JSON (`"Positive"`, `"TOFMS"`) no longer parses; each has
  `FromStr`.
- `SpectrumRecord::retention_time_sec` is `Option<f64>`;
  `with_retention_time_sec` takes an `f64` or an `Option<f64>`.
- `MsPower` is removed.
- `Error::Format` and `Error::Conformance` are removed; `Error::Vendor`
  exposes its source.
- `SpectrumIter` and `ChromatogramIter` are `Send`.
- `WriteSummary` is not `Copy` or `Eq`, and `WriteOptions` is not `Eq`.
- `openmassspec-arrow` (own version line, 4.0.0): everything moves into a
  module named for the arrow-rs release, `openmassspec_arrow::arrow_60`
  (feature `arrow-60`, default); only version-independent items
  (`SCHEMA_VERSION`, `SCHEMA_VERSION_KEY`, `COLUMNS`,
  `check_schema_version_value`, `SchemaVersionError`) stay at the root. A new
  arrow-rs major is a new module and feature beside it, not a Core release,
  and `BatchError` is per module because it wraps that release's `ArrowError`.
  `SpectrumBatchBuilder::push` returns `Result<(), BatchError>` and runs
  `SpectrumRecord::validate` plus a duplicate-native-id check, so `read_arrow`
  no longer passes NaN or unsorted m/z through; `finish` returns
  `BatchError`. The `precursor_ce_is_nce` column is replaced by
  `precursor_collision_energy_unit` (Utf8, `as_str` label, null when
  unknown); `retention_time_sec` is nullable. Any change to a column type,
  including a new field in a list-of-struct column, bumps `SCHEMA_VERSION`;
  files from the 3.x crate carry no version and are rejected with an error
  that says so.

### Behavior changes

Files that convert today can fail or read differently:

- The mzML writer checks every spectrum and chromatogram before writing it
  and returns `Error::Record { record_id, problem }` for: `intensity` or
  `inv_mobility_per_peak` not the length of `mz` (the mobility array used to
  be dropped silently); NaN or infinite values in any float field, array,
  precursor field or scan window; an `mz` array that is not ascending; a scan
  window with a negative lower limit or lower > upper; `ms_level` 0; a native
  id (or chromatogram id) already written; a precursor with charge,
  intensity or CCS but no selected-ion m/z; a collision energy with no unit;
  a precursor `spectrumRef` naming a spectrum that is not in the output;
  and spectrum-level `inv_mobility` when `mobility_array_kind` is
  `DriftTimeMilliseconds`. With `RecordErrorPolicy::Skip` a rejected record
  is left out, counted in `WriteSummary::spectra_skipped` and
  `spectra_invalid` (`chromatograms_invalid`), and its cause is kept in
  `WriteSummary::issues` (at most `WriteOptions::max_reported_issues`, with
  the typed `WriteIssue::problem`).
- A source that announces more spectra than it yields, with no error for the
  difference, is `Error::SpectrumCountShortfall` unless
  `Check::SpectrumCountShortfall` is allowed (then `RunMetadata`-level
  warning and `WriteSummary::spectrum_count_mismatch`).
- A spectrum whose `analyzer` is missing from `RunMetadata::analyzers` gets
  its own `instrumentConfiguration` (it used to get none and inherit `IC1`).
  The writer now writes the document head after it has read and checked the
  spectra, so when a spectrum fails, `out` is empty and holds no partial
  `<spectrumList>`; a failure in the chromatogram list or an I/O error from
  `out` still leaves an incomplete document (the head and the complete
  spectrum list).
  `<fileContent>` declares only the spectrum kinds written.
- A spectrum with no `retention_time_sec` is `RecordProblem::MissingRetentionTime`
  unless the run declares `RunMetadata::time_axis = TimeAxis::Absent`
  (then a spectrum that has one is `UnexpectedRetentionTime`). The
  conformance harness requires it on every spectrum of a stream or on none.
- JSON written by Core 3 is rejected: a precursor with `collision_energy` or
  `ce_is_nce` fails with a message naming the replacement, and the old
  variant-name labels (`"Positive"`, `"TOFMS"`) are unknown labels. Python
  layers that round-trip record dicts must convert them.
- A spectrum with `scan_mode: None` is a record error
  (`RecordProblem::UnknownScanMode`) that stops the write even under
  `RecordErrorPolicy::Skip`. It used to be written as "profile spectrum".
- `Centroided` picks peaks only from spectra declared `ScanMode::Profile`,
  runs the full record validation first (NaN, unsorted m/z), and rejects a
  "profile" spectrum whose median m/z spacing exceeds 0.5 percent of m/z
  (`RecordProblem::NotProfile`). `scan_mode: None` is a record error. Peak
  weighting joins neighbours only within three median sample spacings, so
  gaps in zero-stripped profile data are no longer averaged across.
- `Activation::CID` is always written as collision-induced dissociation
  (MS:1000133). It used to become beam-type CID (MS:1000422) when the
  analyzer was FTMS; readers that know a scan is beam-type send
  `Activation::HCD`.
- `<scanWindowList>` is written only from `SpectrumRecord::scan_windows`. It
  used to carry the observed m/z range, which is not the instrument scan
  window.
- Empty spectra omit the base-peak and observed-m/z-range terms instead of
  writing 0. A spectrum with no `retention_time_sec` has no scan start time.
- Precursors with `Activation::PD` or no activation carry an
  `openmassspec: activation` userParam (`pd` or `unknown`) in
  `<activation>`. Stepped collision energies are all written.
- `SpectrumRecord::effective_base_peak` reports a NaN intensity instead of
  ignoring it when it is the first value.
- `effective_base_peak` and `effective_mz_range` return `None` for a
  spectrum with no peaks even when `base_peak_mz`, `base_peak_intensity`,
  `low_mz` or `high_mz` are set, so the writer never prints a base peak or
  range of 0.0 for an empty spectrum.
- The conformance harness also rejects invalid records
  (`ConformanceError::InvalidRecord`), duplicate native ids
  (`DuplicateNativeId`), a declared base peak or m/z range on an empty
  spectrum (`DeclaredOnEmptySpectrum`), and an empty spectrum that does not
  carry `WarningKind::EmptySpectrum` (`EmptySpectrum`, which no Core 3
  release returned).
- The Arrow builder writes no base-peak or m/z-range value for an empty
  spectrum, whatever the record declares.

### Added

- `Error::Record { record_id, problem }` and `RecordProblem` (both
  `#[non_exhaustive]`), `SpectrumRecord::validate` and
  `ChromatogramRecord::validate` (the same checks the writer runs),
  `Error::record`, `RecordProblem::Other { code, message }` and
  `RecordProblem::other`, so readers and the Arrow bridge report problems
  through Core's error.
- `Warning` and `WarningKind` (with `Other(code)` for reader-defined kinds),
  and a `warnings` field on `SpectrumRecord`, `ChromatogramRecord` and
  `RunMetadata` (`with_warning` on all three, `with_warnings` on
  `ChromatogramRecord` and `RunMetadata`). The writer emits each as
  `<userParam name="openmassspec: warning CODE" value="MESSAGE"/>` and
  counts them per code in `WriteSummary::warning_counts`.
- `Leniency` and `Check` (`UnknownScanMode`, `DanglingPrecursorRef`,
  `UnknownCollisionEnergyUnit`, `SpectrumCountShortfall`):
  `WriteOptions::with_leniency` and `Centroided::with_leniency` let the named
  checks continue instead of failing. Each affected record gets a `Warning`.
  Built-in check names (`as_str`, `FromStr`) are what command lines and
  Python keywords accept. `Check` is open: `Check::Other(code)` and
  `Check::other(code)` let a reader define a lenient check without a Core
  release. It is not `Copy`, so `Leniency::allows` takes `&Check`.
- `WriteSummary::issues`, `issues_truncated`, `warning_counts`,
  `spectra_invalid`, `chromatograms_invalid`, `has_warnings`;
  `WriteOptions::max_reported_issues`; `RecordKind`, `WriteIssue`.
- `SpectrumRecord::scan_windows: Vec<ScanWindow>` (the instrument's
  acquisition ranges; `with_scan_window(lower, upper)` appends),
  `ScanWindow` and `CollisionEnergy` (neither is `Copy`),
  `CollisionEnergyUnit`, `ParseLabelError`, `TimeAxis` and
  `RunMetadata::time_axis`. `Check::other` maps a built-in code to the
  built-in variant; `Leniency::all()` covers built-in checks only.
- `WarningKind::EmptySpectrum` (code `empty_spectrum`): a reader sets it on
  a spectrum with no peaks, and the conformance harness requires it.
  `Centroided` sets it when its noise floor removes every peak.
- `RunMetadata::unstated: Vec<Check>`, `RunMetadata::with_unstated(check)`
  and `with_unstated_checks(checks)`: a source declares that its format
  never states a value. Only `Check::UnknownScanMode` and
  `Check::UnknownCollisionEnergyUnit` are honoured. The run gets a
  `WarningKind::UnstatedBySource` warning (code `unstated_by_source`) when a
  record needed the declaration. `Check` implements `Serialize` and
  `Deserialize` as its name.
- The error messages for `UnknownScanMode`, `CollisionEnergyUnitUnknown`,
  `DanglingPrecursorRef` and `SpectrumCountShortfall` name the check that
  allows them.
- `ConformanceError::DeclaredOnEmptySpectrum { native_id, field }` and
  `ConformanceError::UnhonouredDeclaration { check }` (a `RunMetadata::unstated`
  entry other than the two honoured ones, found by
  `assert_source_invariants`).
- Documented rule: a collision-energy ramp is not an entry in
  `PrecursorInfo::collision_energies`. Core has no ramp or cell-role field in
  4.0.
- `MIGRATING-4.0.md`: before and after code for reader authors, users of
  records and Python users.
- `openmassspec-arrow`: columns `precursor_collision_energies`,
  `scan_windows` and `warnings` (code and message), appended at the end;
  `openmassspec.schema_version` in the schema metadata with
  `check_schema_version`; `SpectrumBatchBuilder::finish_batch`, which keeps
  the builder (and its duplicate-id memory) for the next batch of a stream.

## [3.0.0] - 2026-10-11

This release is intended to be the last breaking release of the core API:
public types are `#[non_exhaustive]`, so later field, variant, and CV-term
additions are minor releases. Reader authors: see
[MIGRATING-3.0.md](MIGRATING-3.0.md) for step-by-step instructions.

### Changed

- **Breaking:** `SpectrumSource::iter_spectra` and `iter_chromatograms` now
  yield `openmassspec_core::Result<SpectrumRecord>` /
  `Result<ChromatogramRecord>` (aliases `SpectrumIter<'a>` and
  `ChromatogramIter<'a>`). A record the parser cannot decode is yielded as
  `Err` (wrap vendor errors with `Error::vendor`) instead of being skipped.
  The error type is the shared `openmassspec_core::Error`, not an associated
  type, so `dyn SpectrumSource` and adapters such as `Centroided` work across
  vendors unchanged.
- **Breaking:** the mzML writer propagates record errors. `write_mzml` and
  `write_indexed_mzml` return `openmassspec_core::Result<WriteSummary>`
  (was `std::io::Result<()>`) and stop at the first `Err` record.
  `write_mzml_with_compression` / `write_indexed_mzml_with_compression` are
  replaced by `write_mzml_with_options` / `write_indexed_mzml_with_options`
  taking `WriteOptions` (compression and `RecordErrorPolicy`).
- **Breaking:** `SpectrumRecord`, `PrecursorInfo`, `ChromatogramRecord`,
  `RunMetadata`, `CvTerm`, `Polarity`, `ScanMode`, `Analyzer`, `MsPower`,
  `Activation`, `Compression`, `MobilityArrayKind`, `Error`, and
  `conformance::ConformanceError` (and its variants) are `#[non_exhaustive]`.
  Build records with the new constructors and `with_*` setters; match enums
  with a wildcard arm.
- **Breaking:** `CvTerm::accession` and `CvTerm::name` are
  `Cow<'static, str>`. `CvTerm::new` accepts `&'static str` or `String`.
- **Breaking:** `SpectrumSource::additional_processing_steps` returns
  `Vec<CvTerm>` (was `Vec<(&'static str, &'static str)>`).
- **Breaking:** `conformance::assert_source_invariants` reports an `Err`
  item as `ConformanceError::Source { position, error }` and accepts
  `?Sized` sources.
- The repository is a Cargo workspace. All crates share version 3.0.0.
- The emitted `<cv id="MS">` entry names the `psi-ms.obo` release the
  writer's terms are generated from (4.2.4, with its tagged source URL).
- MSRV stays at 1.88.

### Added

- `openmassspec_core::cv`: typed `cv::Term` constants for every PSI-MS / UO
  term the writer emits, generated from HUPO-PSI `psi-ms.obo` 4.2.4 by
  `scripts/gen-cv.py` (term list in `scripts/cv-terms.txt`), plus
  `cv::lookup`, `cv::ALL`, `cv::PSI_MS_VERSION`, and
  `cv::PSI_MS_SOURCE_URL`. `CvTerm` implements `From<cv::Term>`.
- Constructors and builder setters: `SpectrumRecord::new`,
  `ChromatogramRecord::new`, `RunMetadata::new`, `PrecursorInfo::default`,
  and a `with_<field>` setter for every field (setters for `Option` fields
  accept `T` or `Option<T>`), plus `SpectrumRecord::with_peaks` and
  `with_extra` on `SpectrumRecord` and `RunMetadata`.
- `WriteOptions`, `RecordErrorPolicy` (`Fail` by default, opt-in `Skip`),
  and `WriteSummary` (spectra and chromatograms written and skipped).
- `WriteOptions::spool_dir` / `with_spool_dir`: where the writer puts its
  temporary spectrum file (default `std::env::temp_dir()`).
- `as_str` on `Polarity`, `ScanMode`, `Analyzer`, `Activation`, and
  `MobilityArrayKind`: the stable labels used in Arrow batches.
- `PartialEq` on `SpectrumRecord`, `PrecursorInfo`, `ChromatogramRecord`,
  `RunMetadata`; `Hash` on `CvTerm`.
- `MIGRATING-3.0.md` for reader authors.

### Removed

- **Breaking:** the `arrow` feature of `openmassspec-core`. The Arrow bridge
  is the new `openmassspec-arrow` crate in this repository, with the same
  `spectrum_record_schema` and `SpectrumBatchBuilder` API and Arrow schema.
  `openmassspec-core` has no Arrow dependency.
- `write_mzml_with_compression` and `write_indexed_mzml_with_compression`
  (use the `*_with_options` functions).

### Fixed

- mzML writer: `<software id>` (and every `processingMethod softwareRef`)
  is a valid `xs:ID`. It was the raw `RunMetadata::software_name`, so a name
  with spaces or a leading digit failed XSD validation. It is sanitized like
  `<run id>` (prefix `software_`), and `<run id>` never collides with it.
  The `MS:1000799` cvParam keeps the original name as its value.
- mzML writer: `<spectrumList count>` is the number of `<spectrum>`
  elements written. It was taken from `spectrum_count_hint()` before
  iteration, so it was `0` when the hint was `None`, wrong when the hint
  was wrong, and included skipped spectra under `RecordErrorPolicy::Skip`.
  The writer now holds encoded spectra until the source is exhausted (in
  memory up to 64 MiB, then in a temporary file in
  `WriteOptions::spool_dir`, removed when the write ends), then writes the
  list. Indexed-mzML offsets and `<fileChecksum>` cover the final bytes.
  The writer signatures are unchanged (`W: Write`).
- mzML writer: spectrum and chromatogram `index` attributes are 0-based and
  consecutive in written order, as mzML requires. They were copied from
  `SpectrumRecord::index` / `ChromatogramRecord::index`, so skipped records
  left gaps. `id` still carries the source native id / chromatogram id.
- `CvTerm` deserialization no longer leaks or interns strings; deserialized
  terms own their strings.
- Readers can no longer drop decode errors through `SpectrumSource`, and the
  writer no longer accepts a stream with silently missing records.

### Migration

Before (2.x reader):

```rust
impl SpectrumSource for Reader {
    fn iter_spectra<'a>(&'a mut self) -> Box<dyn Iterator<Item = SpectrumRecord> + 'a> {
        Box::new((0..self.n).filter_map(move |i| self.decode(i).ok()))
    }
}

SpectrumRecord { index: i, scan_number: i as u32 + 1, native_id, ms_level: 2,
                 polarity: Some(Polarity::Positive), mz, intensity, /* all fields */ }
```

After (3.0 reader):

```rust
impl SpectrumSource for Reader {
    fn iter_spectra<'a>(&'a mut self) -> SpectrumIter<'a> {
        Box::new((0..self.n).map(move |i| self.decode(i).map_err(Error::vendor)))
    }
}

SpectrumRecord::new(i, i as u32 + 1, native_id)
    .with_ms_level(2)
    .with_polarity(Polarity::Positive)
    .with_peaks(mz, intensity)
```

Writer callers:

```rust
// 2.x
write_mzml_with_compression(&mut src, &mut out, Compression::NoCompression)?; // io::Result<()>
// 3.0
let summary = write_mzml_with_options(
    &mut src,
    &mut out,
    &WriteOptions::new().with_compression(Compression::NoCompression),
)?; // openmassspec_core::Result<WriteSummary>
```

Arrow users replace the `arrow` feature with the `openmassspec-arrow` crate
and `openmassspec_core::arrow::` with `openmassspec_arrow::`.

## [2.0.1] - 2026-10-10

### Fixed

- mzML writer: normalized collision energy is now `MS:1000138` with unit
  `UO:0000187` (percent). It was emitted as `MS:1002013`, which is
  "collision energy ramp start".
- mzML writer: activation terms checked against the PSI-MS CV. SID is now
  `MS:1000136` (was beam-type CID), MPID is `MS:1000435` "photodissociation"
  (was a mismatched `MS:1002481` accession/name pair), and EThcD adds
  `MS:1002631` next to ETD. PD has no matching PSI-MS term and no longer
  claims in-source CID (`MS:1001880`).
- mzML writer: when a precursor's activation is unknown, and for chromatogram
  precursors, `<activation>` no longer defaults to CID; it carries no
  dissociation-method term.
- mzML writer: restored the acquisition-software `<software>` entry
  (`id="acquisition_software"`) documented in 1.4.0. It was dropped by the
  zlib compression change, so `RunMetadata::acquisition_software_name` was
  silently ignored.
- mzML writer: `<run id>` is now a valid `xs:ID`. It used the raw source file
  name, so names starting with a digit or containing spaces failed XSD
  validation. Invalid characters become `_`, and a `run_` prefix is added
  when needed. Names that were already valid are unchanged.
- Indexed mzML: `<fileChecksum>` now covers the document up to and including
  the `<fileChecksum>` open tag, as the mzML 1.1 specification requires. It
  stopped after `</indexList>`, so a reader that verifies the checksum would
  report a mismatch.
- Indexed mzML: `<offset>` and `<indexListOffset>` values now point at the
  element's `<` rather than at the leading indentation.
- `CvTerm` deserialization leaks each distinct accession string once and
  reuses it. It leaked a new string for every term deserialized, so memory
  grew without bound in long-running consumers.

## [2.0.0] - 2026-09-27

### Changed

- **Breaking:** the `arrow` feature now uses arrow 60 (was 59). Code that
  passes this crate's `RecordBatch`/`Schema` values to other arrow crates must
  also use arrow 60. Reader crates that implement `SpectrumSource` need a
  major (or pre-1.0 minor) release to adopt this version.
- **Breaking:** MSRV raised from 1.85 to 1.88, which arrow 60 requires.

### Added

- Arrow spectrum batches now carry `acquisition_event_id` and the namespaced
  `extra` map. The map uses the Arrow-spec field names `entries`, `key`, and
  `value`. `ChromatogramRecord` can be serialized for Python bindings.

## [1.5.0] - 2026-08-12

### Added

- `SpectrumRecord::extra` and `RunMetadata::extra` provide namespaced
  reader-specific string key/value metadata, while
  `SpectrumRecord::acquisition_event_id` provides a typed numeric grouping
  identifier. The mzML writer projects these values as `userParam` entries.
  Reader crates can adopt the new fields after this core release; acquisition
  mode remains deferred in #17.

## [1.4.0] - 2026-07-28

### Added

- The mzML writer now zlib-compresses (`MS:1000574`) binary data arrays
  (m/z, intensity, per-peak ion mobility, and chromatogram time/intensity)
  by default in `write_mzml`/`write_indexed_mzml`, instead of always
  emitting them uncompressed under a hardcoded `MS:1000576` ("no
  compression") cvParam. Output from downstream vendor crates was
  multiples larger than msconvert/OpenMS output for the same run as a
  result. New `write_mzml_with_compression`/
  `write_indexed_mzml_with_compression` entry points and a `Compression`
  enum (`Zlib` default, `NoCompression` to keep the previous byte layout)
  give callers explicit control; the `<fileChecksum>` SHA-1 in indexed
  output needed no code change since it already hashes the bytes actually
  written, whichever codec produced them. Numpress support is left as a
  follow-up. Contributed by @Nabejo (closes #8).
- Unit tests for the hand-rolled SHA-1 implementation backing indexed
  mzML's `<fileChecksum>` (`src/mzml.rs`), checked against NIST/FIPS
  180-1 test vectors and message lengths chosen to exercise the
  padding-block boundaries (empty, 56, 64, and 1000 bytes), plus a
  streaming-vs-single-shot equivalence check. Also adds an integration
  test that generates a small indexed-mzML document, recomputes its
  checksum with a second, independent SHA-1 implementation, and asserts
  it matches the embedded `fileChecksum`. Previously nothing in the
  crate would have caught a future refactor silently breaking the hash
  (contributed by @Nabejo, closes #11).
- `RunMetadata::acquisition_software_name` and
  `RunMetadata::acquisition_software_version`, both `Option<String>`,
  carrying the name/version of the original vendor acquisition software
  that recorded a run (Xcalibur, MassHunter, Analyst, LabSolutions, etc).
  This is distinct from the existing `software_name`/`software_version`
  fields, which identify the vendor-reader crate producing the mzML, not
  the instrument-control software that acquired the data. `softwareList`
  previously hardcoded a single `<software>` entry for the reader itself,
  so this provenance was dropped even where a vendor reader's own
  instrument-method metadata already exposes it - msconvert-produced
  files preserve it, ours did not. The writer now emits a second
  `<software>` entry (fixed id `acquisition_software`, since an
  arbitrary vendor-reported name may contain characters, such as a
  space, that are not valid in an XML `xs:ID`) when
  `acquisition_software_name` is present, using the same generic
  `MS:1000799` ("custom unreleased software tool") cvParam already used
  for the reader's own entry; mapping specific vendor names to their own
  PSI-MS CV term is left for a follow-up; each vendor string would need
  to be checked against the CV rather than guessed. Adding these fields
  is a source-breaking change for any code that constructs a
  `RunMetadata` literal - existing vendor crates need two lines added
  (both may default to `None`) at their `RunMetadata` construction
  site(s) (closes #10, contributed by @Nabejo).

### Fixed

- `write_mzml`/`write_indexed_mzml` now emit an `MS:1000035` ("peak
  picking") `<processingMethod>` step in the `<dataProcessingList>` when
  the spectrum stream passed in has been wrapped in `Centroided`;
  previously only the blanket `MS:1000544` ("Conversion to mzML") step
  was ever recorded, so mzML written from a centroided stream carried
  per-spectrum centroid-mode cvParams with no matching processing-history
  entry - a provenance gap most mzML consumers/validators expect to be
  internally consistent. Added `SpectrumSource::additional_processing_steps`
  (default: none) so adapters can advertise steps like this; sources that
  don't use `Centroided` are unaffected and produce byte-for-byte
  identical output (closes #9, contributed by @Nabejo).

## [1.3.0] - 2026-07-24

### Added

- `RunMetadata::instrument_serial_number`, an `Option<String>` carrying the
  physical instrument's serial number. The writer emits it as an
  `MS:1000529` ("instrument serial number") cvParam on the default
  `instrumentConfiguration` when present. Adding this field is a
  source-breaking change for any code that constructs a `RunMetadata`
  literal - existing vendor crates need one line added at their
  `RunMetadata` construction site(s) (closes #7).
- `RunMetadata::analyzers`, a `Vec<Analyzer>` declaring the instrument's
  physical mass-analyzer components. Each entry gets its own
  `<instrumentConfiguration>` (`IC2`, `IC3`, ...) with the matching PSI-MS
  analyzer-component cvParam, and `write_spectrum` now reads
  `SpectrumRecord::analyzer` (previously captured but never emitted) to add
  a per-spectrum `instrumentConfigurationRef`, so hybrid instruments that
  switch analyzers scan-to-scan (e.g. quad/ion-trap MS2 vs Orbitrap MS1 on
  a Fusion) keep that identity instead of losing it to a single blanket
  `IC1`. Leaving `analyzers` empty keeps the previous single-`IC1`-for-
  everything output byte-for-byte. Also source-breaking the same way as
  `instrument_serial_number` above (closes #6).
- `PrecursorInfo::ccs`, an `Option<f64>` carrying the selected ion's
  collision cross-sectional area in square angstroms. The writer emits it
  as an `MS:1002954` ("collisional cross sectional area") cvParam on the
  precursor's `selectedIon` when present, and it round-trips through the
  optional `arrow` feature's `precursor_ccs` column. This is the shared-
  schema field OpenTimsTDF#14 (Bruker 1/K0) and OpenWRaw#10 (Waters drift
  time) need once they convert their vendor-native ion-mobility values to
  CCS - previously there was nowhere in this crate to put the result.
  Source-breaking the same way as the two entries above (closes #5).

### Fixed

- The `arrow` feature's `SpectrumBatchBuilder` now includes a `faims_cv`
  column. `SpectrumRecord::faims_cv` (added in 1.2.0) was the one field
  missing from the schema's otherwise-complete 1:1 mirror of
  `SpectrumRecord`/`PrecursorInfo` - Arrow consumers silently lost FAIMS
  compensation voltage even though the mzML writer emitted it correctly.

## [1.2.0] - 2026-07-15

### Added

- `SpectrumRecord::faims_cv`, an `Option<f64>` carrying FAIMS compensation
  voltage in volts. The writer emits it as a scan-level `MS:1001581`
  ("FAIMS compensation voltage") cvParam when present. Adding this field
  is a source-breaking change for any code that constructs a
  `SpectrumRecord` literal without `..Default::default()` (there is no
  `Default` impl) - existing vendor crates need one line added at their
  `SpectrumRecord` construction site(s) (closes #3).

### Fixed

- `write_mzml`/`write_indexed_mzml` now call `SpectrumSource::iter_chromatograms`
  and emit a `<chromatogramList>` (with a second `<index name="chromatogram">`
  block in the indexed variant) when the source yields anything; previously
  chromatogram data had no path to output regardless of vendor (closes #1).
- `write_prologue` now emits the `<run startTimeStamp="...">` attribute
  from `RunMetadata.start_timestamp` when present. All five vendor crates
  already populate this field; the writer was silently dropping it
  (closes #2).

## [1.1.1] - 2026-07-12

### Changed

- Bumped `arrow-array`/`arrow-schema`/`arrow-buffer` from `^58` to `^59`
  (optional `arrow` feature). No public API change; this unblocks
  downstream crates that need `arrow`'s `pyarrow` feature to build
  against pyo3 0.29 (only one pyo3 version can be linked per binary).

## [1.1.0] - 2026-07-12

### Added

- `Centroided<S>`, a `SpectrumSource` adapter that centroids every
  profile-mode spectrum a wrapped source yields (local-maxima peak
  picking; the picked m/z, and inverse mobility when present, is the
  intensity-weighted centroid over each apex and its immediate
  neighbors). Spectra already tagged `ScanMode::Centroid` pass through
  unchanged, so wrapping a source is idempotent. An optional
  `with_min_intensity` builder method discards picked peaks below a
  noise floor. Composes with `write_mzml`/`write_indexed_mzml` and the
  Arrow bridge with no special-casing, since it is just another
  `SpectrumSource`.

## [1.0.0] - 2026-07-10

Renamed from `openproteo-core`. The vendor raw-file readers this crate
underpins (Thermo, Bruker, Waters, with Agilent and SCIEX joining the
suite) are used as much in metabolomics and lipidomics as in proteomics,
so the umbrella naming moved from proteomics-specific to general mass
spectrometry. No API or behavioral changes from `openproteo-core` 1.0.1;
version reset to 1.0.0 to reflect that this is a new package identity on
crates.io (the old `openproteo-core` name stays published and frozen at
1.0.1, it is not superseded in place). See
[openproteo-core's CHANGELOG](https://github.com/Sigilweaver/OpenProteoCore/blob/main/CHANGELOG.md)
for pre-rename history.

### Changed

- Package renamed `openproteo-core` -> `openmassspec-core`.

## [1.0.1] - 2026-05-22

Documentation polish to bring the crate landing page in line with the
rest of the OpenProteo stack. No API or behavioural changes.

### Changed

- README rewritten with CI / crates.io / docs.rs / license badges, a
  stack callout pointing at the sibling vendor readers, and a link to
  the unified docs hub at `sigilweaver.app/openproteo/docs`.
- `Cargo.toml`: `homepage` now points to the docs site, `documentation`
  field added (docs.rs), and a `[package.metadata.docs.rs]` block was
  added so docs.rs renders all features (`arrow`).

### Removed

- `ROADMAP.md` (internal planning artifact; no longer tracked).

## [1.0.0] - 2026-05-21

First stable release. No API changes from `0.1.0`; promoted to `1.0.0`
to align with the rest of the OpenProteo stack and to make the crate's
stability contract explicit. `0.1.0` has been yanked from crates.io.

### Changed

- MSRV bumped from 1.75 to 1.85 to track the `arrow-58.x` toolchain
  requirement (`edition = "2024"` Cargo feature) and to align with the
  rest of the OpenProteo stack.

## [0.1.0]

Initial published shape of the crate. This release defines the
vendor-neutral foundation the vendor parsers
(`opentfraw`, `opentimstdf`, `openwraw`) build on.

### Added

- Vendor-neutral record types: `SpectrumRecord`, `PrecursorInfo`,
  `ChromatogramRecord`, `RunMetadata`, `CvTerm`.
- Standard enumerations: `Polarity`, `Analyzer`, `ScanMode`, `MsPower`,
  `Activation`, `MobilityArrayKind`.
- `SpectrumSource` trait that every vendor parser implements; default
  empty `iter_chromatograms` and `spectrum_count`.
- Canonical mzML 1.1.0 writer (`write_mzml`) and indexed-mzML writer
  (`write_indexed_mzml`) with `<indexList>` and SHA-1 footer.
- Conformance harness (`assert_source_invariants` /
  `assert_iter_invariants`) with structured `ConformanceError`
  variants (peak-array length, mobility-array length, retention-time
  monotonicity, MS-level / polarity, precursor presence, index
  sequence, empty spectrum).
- Optional `arrow` feature: zero-copy `SpectrumBatchBuilder` and the
  canonical `spectrum_record_schema()` for downstream Arrow / Parquet
  / Lance consumers.
- Aggregate `Error` enum (`thiserror`-based) covering I/O, decode, and
  conformance failures.

### Policy

- MSRV pinned at Rust 1.75.
- `#![forbid(unsafe_code)]` crate-wide.
- License: Apache-2.0.

[1.0.0]: https://github.com/Sigilweaver/OpenMassSpecCore/releases/tag/v1.0.0-openmassspec
[0.1.0]: https://github.com/Sigilweaver/OpenMassSpecCore/releases/tag/v0.1.0
