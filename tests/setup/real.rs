//! The files of the first signed list, as measured on 2026-12-13, from their makers' addresses.

use sixstar::engine::fetch::{Kind, Package};

fn package(
    name: &str,
    version: &str,
    address: &str,
    size: u64,
    sha256: &str,
    kind: Kind,
    unpacked_size: u64,
) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: vec![address.to_owned()],
        size,
        sha256: sha256.parse().expect("a SHA-256"),
        kind,
        unpacked_size,
    }
}

pub(crate) fn larp() -> Package {
    package(
        "larp",
        "v1.3.1",
        "https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip",
        134_542_175,
        "f290cb841ea9287383e3ba559795ff3d44477ae27f0ca99d64f7c9e738be999e",
        Kind::Zip,
        249_249_481,
    )
}

pub(crate) fn proton() -> Package {
    package(
        "proton",
        "GE-Proton11-17",
        "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-17/GE-Proton11-17-x86_64.tar.gz",
        598_770_705,
        "2ea856b78585da26858095001c2f41daae4b418c024d26aa752e7b260fe94c78",
        Kind::TarGz,
        2_500_000_000,
    )
}

pub(crate) fn umu() -> Package {
    package(
        "umu",
        "1.4.4",
        "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar",
        430_080,
        "eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851",
        Kind::Tar,
        430_080,
    )
}

pub(crate) fn sdl3() -> Package {
    package(
        "sdl3",
        "3.4.22",
        "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip",
        1_168_379,
        "274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417",
        Kind::Zip,
        3_000_000,
    )
}

pub(crate) fn d3dcompiler() -> Package {
    package(
        "d3dcompiler",
        "47",
        "https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab",
        9_495_635,
        "d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486",
        Kind::CabinetMember {
            member: "fil3585cb2ea5db13cc0838f8d06b5c9679".to_owned(),
            name: "d3dcompiler_47.dll".to_owned(),
            size: 4_753_904,
            sha256: "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914"
                .parse()
                .expect("a SHA-256"),
        },
        4_753_904,
    )
}

pub(crate) fn runtime() -> Package {
    package(
        "runtime",
        "4.0.20261209.273066",
        "https://repo.steampowered.com/steamrt4/images/4.0.20261209.273066/SteamLinuxRuntime_4.tar.xz",
        175_324_116,
        "137c4bbb3527de425518e404b9b188c88f07886fecc29504134f29e7f28ee0ef",
        Kind::TarXz,
        800_000_000,
    )
}
