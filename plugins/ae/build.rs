// Writes the PiPL resource of the effect (the pipl crate) that After Effects reads to list the plugin.
use pipl::*;

// The effect API version the plugin is built against (PF_PLUG_IN_VERSION and PF_PLUG_IN_SUBVERS of the bindings of the after-effects crate).
const PF_PLUG_IN_VERSION: u16 = 13;
const PF_PLUG_IN_SUBVERS: u16 = 28;

#[rustfmt::skip]
fn main() {
    // The cfg names the after-effects crate's macros test in the plugin's own crate.
    for name in ["does_dialog", "with_premiere", "threaded_rendering", "catch_panics", "uses_audio", "sends_update_params_ui", "gpu_render", "smart_render"] {
        println!("cargo::rustc-check-cfg=cfg({name})");
    }
    // Panics in the effect are caught and shown as an error, not unwound into After Effects.
    println!("cargo:rustc-cfg=catch_panics");
    // The effect asks for PF_Cmd_UPDATE_PARAMS_UI, where it shows the warnings of its last render.
    println!("cargo:rustc-cfg=sends_update_params_ui");
    pipl::plugin_build(vec![
        Property::Kind(PIPLType::AEEffect),
        Property::Name("Lensed"),
        Property::Category("Lensed"),
        #[cfg(target_os = "windows")]
        Property::CodeWin64X86("EffectMain"),
        #[cfg(target_os = "macos")]
        Property::CodeMacIntel64("EffectMain"),
        #[cfg(target_os = "macos")]
        Property::CodeMacARM64("EffectMain"),
        Property::AE_PiPL_Version { major: 2, minor: 0 },
        Property::AE_Effect_Spec_Version { major: PF_PLUG_IN_VERSION, minor: PF_PLUG_IN_SUBVERS },
        Property::AE_Effect_Version { version: 0, subversion: 1, bugversion: 1, stage: Stage::Develop, build: 1 },
        Property::AE_Effect_Info_Flags(0),
        Property::AE_Effect_Global_OutFlags(
            OutFlags::DeepColorAware |
            OutFlags::NonParamVary |
            OutFlags::SendUpdateParamsUI |
            OutFlags::WideTimeInput
        ),
        Property::AE_Effect_Global_OutFlags_2(
            OutFlags2::FloatColorAware |
            OutFlags2::SupportsSmartRender |
            OutFlags2::ParamGroupStartCollapsedFlag |
            OutFlags2::SupportsGetFlattenedSequenceData
        ),
        Property::AE_Effect_Match_Name("org.lensed.lens"),
        Property::AE_Reserved_Info(8),
        Property::AE_Effect_Support_URL(""),
    ])
}
