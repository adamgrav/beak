# Blood publishes prebuilt compilers. The archive holds `blood` and its
# precompiled standard library, which must stay side by side.
{ pkgs }:
pkgs.stdenvNoCC.mkDerivation (finalAttrs: {
  pname = "blood";
  version = "0.0.23";

  src = pkgs.fetchurl {
    url = "https://github.com/anomalyco/blood/releases/download/v${finalAttrs.version}/blood-${finalAttrs.version}-macos-arm64.tar.gz";
    hash = "sha256-8hGHioWeLCMKlSCSoQsHl5eDr8GNaKsyH06pJ8PjQ1U=";
  };

  sourceRoot = ".";
  dontConfigure = true;
  dontBuild = true;
  # Stripping or patching would break the upstream ad hoc signature.
  dontFixup = true;

  installPhase = ''
    runHook preInstall
    mkdir -p $out/libexec/blood $out/bin
    cp -R blood blood-dev std-store share LICENSE THIRD-PARTY-NOTICES.md UNICODE-LICENSE.txt $out/libexec/blood/
    ln -s ../libexec/blood/blood $out/bin/blood
    ln -s ../libexec/blood/blood-dev $out/bin/blood-dev
    runHook postInstall
  '';

  meta = {
    description = "Compiler and standard library for the Blood language";
    homepage = "https://blood-lang.org";
    license = pkgs.lib.licenses.mit;
    platforms = [ "aarch64-darwin" ];
    mainProgram = "blood";
  };
})
