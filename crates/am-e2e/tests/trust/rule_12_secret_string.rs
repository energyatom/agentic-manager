//! RULE-12 trust test (story 2.5, AD-17; matrix row 22): a `SecretString`
//! cannot be printed, serialised or cloned. `Debug`, `Display` (and so
//! `ToString`), `serde::Serialize`, `Clone` and `Copy` are each checked as a
//! negative impl: the probe below is ambiguous, and the file stops
//! compiling, as soon as `SecretString` implements one of them.
//! am-domain's `compile_fail` doctests on `SecretString` hold the same four
//! checks as code that must not compile (`just doctest`).
//!
//! A guard, green before the story: `SecretString` has had none of these
//! impls since 1.x. Its red run is a logged mutation (a temporary
//! `#[derive(Debug)]` on `SecretString` stops this file compiling), as the
//! story plan's Conflicts 2 says. Written first (tester, 2026-11-25).
#![forbid(unsafe_code)]

use am_domain::SecretString;

// Each probe trait has a blanket impl for every type and a second one for
// the types that implement the checked trait. Naming the probe's item for
// `SecretString` with the marker left to inference compiles only while the
// first impl is the one that applies.

trait ProbeDebug<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeDebug<()> for T {}
struct HasDebug;
impl<T: ?Sized + std::fmt::Debug> ProbeDebug<HasDebug> for T {}

trait ProbeDisplay<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeDisplay<()> for T {}
struct HasDisplay;
impl<T: ?Sized + std::fmt::Display> ProbeDisplay<HasDisplay> for T {}

trait ProbeToString<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeToString<()> for T {}
struct HasToString;
impl<T: ?Sized + ToString> ProbeToString<HasToString> for T {}

trait ProbeSerialize<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeSerialize<()> for T {}
struct HasSerialize;
impl<T: ?Sized + serde::Serialize> ProbeSerialize<HasSerialize> for T {}

trait ProbeClone<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeClone<()> for T {}
struct HasClone;
impl<T: Clone> ProbeClone<HasClone> for T {}

trait ProbeCopy<Marker> {
    fn absent() {}
}
impl<T: ?Sized> ProbeCopy<()> for T {}
struct HasCopy;
impl<T: Copy> ProbeCopy<HasCopy> for T {}

/// Row 22: none of `Debug`, `Display`, `ToString`, `Serialize`, `Clone`
/// or `Copy` holds for `SecretString`. The probes are resolved at compile
/// time; calling them only shows the file built.
#[test]
fn a_secret_string_cannot_be_printed_serialised_or_cloned() {
    <SecretString as ProbeDebug<_>>::absent();
    <SecretString as ProbeDisplay<_>>::absent();
    <SecretString as ProbeToString<_>>::absent();
    <SecretString as ProbeSerialize<_>>::absent();
    <SecretString as ProbeClone<_>>::absent();
    <SecretString as ProbeCopy<_>>::absent();

    // The probes do detect an impl: `String` has all four printable or
    // cloneable impls, so each second impl applies to it (checked here
    // through the marker named explicitly, which always resolves).
    <String as ProbeDebug<HasDebug>>::absent();
    <String as ProbeDisplay<HasDisplay>>::absent();
    <String as ProbeToString<HasToString>>::absent();
    <String as ProbeSerialize<HasSerialize>>::absent();
    <String as ProbeClone<HasClone>>::absent();
    <u8 as ProbeCopy<HasCopy>>::absent();
}
