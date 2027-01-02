pub mod build;
pub mod cmake;
pub mod cpp_index;
pub mod csolution;
pub mod cubemx;
pub mod diagnostics;
pub mod git;
pub mod migrate;
pub mod packs;
pub mod search;
pub mod target_options;
pub mod uvprojx;
pub mod uvprojx_tree;

pub use build::*;
pub use cmake::*;
pub use cpp_index::*;
pub use csolution::*;
pub use cubemx::*;
pub use diagnostics::*;
pub use git::*;
pub use migrate::*;
pub use packs::*;
pub use search::*;
pub use target_options::*;
pub use uvprojx::*;
pub use uvprojx_tree::*;

use mcu_engine::{McuResult, ProjectModel};
use std::path::{Path, PathBuf};

fn find_first_with_ext(dir: &Path, suffix_lower: &str, subdirs: &[&str]) -> Option<PathBuf> {
    let scan_dir = |d: &Path| -> Option<PathBuf> {
        let mut matches: Vec<PathBuf> = std::fs::read_dir(d)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_lowercase().ends_with(suffix_lower))
            })
            .collect();
        matches.sort();
        matches.into_iter().next()
    };
    if let Some(p) = scan_dir(dir) {
        return Some(p);
    }
    for sub in subdirs {
        let sd = dir.join(sub);
        if sd.is_dir() {
            if let Some(p) = scan_dir(&sd) {
                return Some(p);
            }
        }
    }
    None
}

/// Unified project inspector honoring coexistence priority from `docs/plan.md`:
/// - Explicit `.uvprojx` -> Keil5
/// - Explicit `.csolution.yml`/`.csolution.yaml` -> CMSIS Solution
/// - Directory -> prefers `.uvprojx` (incl. `MDK-ARM/`), then CMake, then `.csolution.yml`
pub fn inspect_project(path: &Path, target_filter: Option<&str>) -> McuResult<ProjectModel> {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if path.is_file() {
        if lower.ends_with(".uvprojx") {
            return inspect_uvprojx(path, target_filter);
        }
        if is_csolution_path(path) {
            return inspect_csolution(path, target_filter);
        }
        return inspect_cmake(path, target_filter);
    }
    if path.is_dir() {
        if let Some(uv) = find_first_with_ext(path, ".uvprojx", &["MDK-ARM"]) {
            return inspect_uvprojx(&uv, target_filter);
        }
        if path.join("CMakePresets.json").is_file()
            || path.join(".cmake").join("api").join("v1").join("reply").is_dir()
        {
            return inspect_cmake(path, target_filter);
        }
        if let Some(sol) = find_first_with_ext(path, ".csolution.yml", &[])
            .or_else(|| find_first_with_ext(path, ".csolution.yaml", &[]))
        {
            return inspect_csolution(&sol, target_filter);
        }
    }
    inspect_cmake(path, target_filter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcu_engine::{DiagnosticSeverity, ErrorCode, ProjectKind};
    use std::path::Path;

    #[test]
    fn parses_keil_uvprojx_with_edge_cases() {
        let dir = tempfile::tempdir().unwrap();
        let uvprojx = dir.path().join("demo.uvprojx");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Project>
  <Targets>
    <Target>
      <TargetName>Debug</TargetName>
      <TargetOption>
        <TargetCommonOption>
          <Device>STM32H723VGTx</Device>
          <Vendor>STMicroelectronics</Vendor>
          <OutputDirectory>.\build\Debug\</OutputDirectory>
          <OutputName>demo</OutputName>
        </TargetCommonOption>
        <BeforeMake><RunUserProg1>1</RunUserProg1><UserProg1Name>pre_build.bat</UserProg1Name></BeforeMake>
        <TargetArmAds>
          <Cads>
            <VariousControls>
              <Define>USE_HAL_DRIVER, FW_TAG=\"v0.1\", STM32H723xx</Define>
              <IncludePath>Core\Inc;Drivers\CMSIS</IncludePath>
              <MiscControls>-O0 -g</MiscControls>
            </VariousControls>
          </Cads>
          <LDads><ScatterFile>MDK-ARM\demo.sct</ScatterFile></LDads>
        </TargetArmAds>
      </TargetOption>
      <Groups>
        <Group>
          <GroupName>App</GroupName>
          <Files>
            <File>
              <FileName>main.c</FileName>
              <FileType>1</FileType>
              <FilePath>..\中文 目录\main.c</FilePath>
            </File>
            <File>
              <FileName>old.c</FileName>
              <FileType>1</FileType>
              <FilePath>..\Core\Src\old.c</FilePath>
              <FileOption><CommonProperty><IncludeInBuild>0</IncludeInBuild></CommonProperty></FileOption>
            </File>
            <File>
              <FileName>startup.s</FileName>
              <FileType>2</FileType>
              <FilePath>.\startup_stm32h723xx.s</FilePath>
            </File>
          </Files>
        </Group>
      </Groups>
    </Target>
    <Target>
      <TargetName>Release</TargetName>
      <TargetOption><TargetCommonOption><Device>STM32H723VGTx</Device></TargetCommonOption></TargetOption>
    </Target>
  </Targets>
  <RTE><packages><package vendor="Keil" name="STM32H7xx_DFP" version="3.1.0"/></packages></RTE>
</Project>"#;
        std::fs::write(&uvprojx, xml).unwrap();

        let model = inspect_uvprojx(&uvprojx, None).unwrap();
        assert_eq!(model.kind, ProjectKind::KeilUvprojx);
        assert_eq!(model.targets.len(), 2);

        let dbg = &model.targets[0];
        assert_eq!(dbg.name, "Debug");
        assert_eq!(dbg.device.as_deref(), Some("STM32H723VGTx"));
        assert_eq!(dbg.defines.len(), 3);
        assert!(dbg.defines[1].contains("v0.1"));
        assert_eq!(dbg.scripts.len(), 1);
        assert_eq!(dbg.files.len(), 3);
        assert!(dbg.files[1].excluded);
        assert!(dbg.files[0].path.contains("中文 目录"));
        assert!(dbg.scatter_file.is_some());

        // Migration detects blocking items (scatter, script, startup.s)
        let out_dir = dir.path().join("migrated");
        let rep = migrate_uvprojx_to_cmake(&uvprojx, Some("Debug"), &out_dir).unwrap();
        assert!(!rep.succeeded);
        assert!(rep.blocking.len() >= 3);
        assert!(out_dir.join("CMakeLists.txt").exists());
        assert!(out_dir.join("migration_report.md").exists());
    }

    #[test]
    fn parses_compiler_diagnostics_and_refuses_stale_artifact_on_failed_build() {
        let log = "\
src/main.c:12:5: error: undeclared identifier 'foo' [-Werror]
src/ctrl.c(44): warning:  #177-D: variable \"x\" was declared but never referenced
arm-none-eabi-ld: undefined reference to `bar'
";
        let diags = parse_diagnostics(log);
        assert_eq!(diags.len(), 3);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].line, Some(12));
        assert_eq!(diags[1].severity, DiagnosticSeverity::Warning);
        assert_eq!(diags[1].code.as_deref(), Some("#177-D"));
        assert_eq!(diags[2].severity, DiagnosticSeverity::Error);

        let dir = tempfile::tempdir().unwrap();
        let store = BuildStore::open(dir.path());
        let elf_path = dir.path().join("demo.elf");
        std::fs::write(&elf_path, mcu_symbols::test_elf::build_demo_elf(
            mcu_symbols::test_elf::DemoCompiler::Gcc,
            [0x22; 16],
            true,
        )).unwrap();

        // Build 1 succeeds
        record_external_build(
            &store,
            "b-1".into(),
            "demo.uvprojx".into(),
            "Debug".into(),
            Some("Debug".into()),
            "UV4.exe".into(),
            dir.path().to_string_lossy().into_owned(),
            Some(0),
            true,
            String::new(),
            vec![elf_path.to_string_lossy().into_owned()],
        ).unwrap();
        assert!(store.resolve_artifact_ref("demo.uvprojx", "Debug", "latest").is_ok());

        // Build 2 fails -> latest must REFUSE to return b-1!
        record_external_build(
            &store,
            "b-2".into(),
            "demo.uvprojx".into(),
            "Debug".into(),
            Some("Debug".into()),
            "UV4.exe".into(),
            dir.path().to_string_lossy().into_owned(),
            Some(2),
            true,
            log.into(),
            vec![elf_path.to_string_lossy().into_owned()],
        ).unwrap();
        let err = store.resolve_artifact_ref("demo.uvprojx", "Debug", "latest").unwrap_err();
        assert_eq!(err.code, ErrorCode::BuildFailed);

        // Multi-artifact build -> AMBIGUOUS_ARTIFACT
        record_external_build(
            &store,
            "b-3".into(),
            "demo.uvprojx".into(),
            "Debug".into(),
            Some("Debug".into()),
            "cmake".into(),
            dir.path().to_string_lossy().into_owned(),
            Some(0),
            false,
            String::new(),
            vec!["a.elf".into(), "b.elf".into()],
        ).unwrap();
        let err = store.resolve_artifact_ref("demo.uvprojx", "Debug", "latest").unwrap_err();
        assert_eq!(err.code, ErrorCode::AmbiguousArtifact);
        let _ = Path::new(".");
    }

    #[cfg(windows)]
    #[test]
    fn cmake_first_build_discovers_new_artifact_and_failure_clears_stale_ref() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ws = root.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(
            root.join("CMakePresets.json"),
            r#"{
                "version": 3,
                "configurePresets": [
                    { "name": "Dev", "binaryDir": "out/dev" }
                ]
            }"#,
        )
        .unwrap();

        let elf_bytes = mcu_symbols::test_elf::build_demo_elf(
            mcu_symbols::test_elf::DemoCompiler::Gcc,
            [0x33; 16],
            true,
        );
        let seed_elf = root.join("seed.elf");
        std::fs::write(&seed_elf, &elf_bytes).unwrap();

        // Fake cmake script that creates out/dev/app.elf on first build
        let ok_cmd = root.join("fake_cmake_ok.cmd");
        std::fs::write(
            &ok_cmd,
            format!(
                "@echo off\r\nif not exist \"%~2\" mkdir \"%~2\"\r\ncopy /Y \"{}\" \"%~2\\app.elf\" >nul\r\nexit /b 0\r\n",
                seed_elf.display()
            ),
        )
        .unwrap();

        let rec1 = build_cmake(&ws, root, "Dev", Some(&ok_cmd), BuildMode::Build, true).unwrap();
        assert!(rec1.succeeded, "first build should succeed: {:?}", rec1.raw_log);
        assert!(rec1.artifact.is_some(), "first build must discover newly generated app.elf");
        assert!(
            rec1.artifact.as_ref().unwrap().elf_path.to_ascii_lowercase().ends_with("app.elf"),
            "unexpected artifact path: {:?}",
            rec1.artifact
        );
        let store = BuildStore::open(&ws);
        assert!(store.resolve_artifact_ref(&root.to_string_lossy(), "Dev", "latest").is_ok());

        // Subsequent failing build must clear candidate_artifacts and artifact
        let fail_cmd = root.join("fake_cmake_fail.cmd");
        std::fs::write(&fail_cmd, "@echo off\r\necho main.c:1:1: error: boom\r\nexit /b 2\r\n").unwrap();
        let rec2 = build_cmake(&ws, root, "Dev", Some(&fail_cmd), BuildMode::Build, true).unwrap();
        assert!(!rec2.succeeded);
        assert!(rec2.artifact.is_none());
        assert!(rec2.candidate_artifacts.is_empty());
        let err = store.resolve_artifact_ref(&root.to_string_lossy(), "Dev", "latest").unwrap_err();
        assert_eq!(err.code, ErrorCode::BuildFailed);
    }

    #[test]
    fn cubemx_discovers_ioc_parses_gpio_and_roundtrips_snapshot_diff_restore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("demo_proj");
        let mdk = root.join("MDK-ARM");
        let core_src = root.join("Core").join("Src");
        let store = dir.path().join("snap_store");
        std::fs::create_dir_all(&mdk).unwrap();
        std::fs::create_dir_all(&core_src).unwrap();

        let uvprojx = mdk.join("demo.uvprojx");
        std::fs::write(
            &uvprojx,
            "<Project><Targets><Target><TargetName>demo</TargetName></Target></Targets></Project>",
        )
        .unwrap();
        let ioc = root.join("demo.ioc");
        std::fs::write(
            &ioc,
            "Mcu.UserName=STM32F103VETx\nMcu.Family=STM32F1\nMcu.Package=LQFP100\nMcu.IP0=GPIO\nMcu.IP1=RCC\nMxCube.Version=6.16.1\nProjectManager.FirmwarePackage=STM32Cube FW_F1 V1.8.5\nProjectManager.TargetToolchain=MDK-ARM V5.32\nPD0.Signal=GPIO_Output\nPD0.GPIO_Label=LED1\nPD0.Mode=Output\n",
        )
        .unwrap();
        let main_c = core_src.join("main.c");
        std::fs::write(&main_c, "int main(void) { return 0; }\n").unwrap();
        let untracked_c = core_src.join("user_notes.c");
        std::fs::write(&untracked_c, "// untracked user file\n").unwrap();

        let model = inspect_project(&uvprojx, None).unwrap();
        assert_eq!(model.kind, ProjectKind::KeilUvprojx);
        assert_eq!(model.ioc_candidates.len(), 1);
        assert!(model.ioc_candidates[0].ends_with("demo.ioc"));

        let summary = parse_ioc_summary(&ioc).unwrap();
        assert_eq!(summary.mcu_name.as_deref(), Some("STM32F103VETx"));
        assert_eq!(summary.package.as_deref(), Some("LQFP100"));
        assert_eq!(summary.peripherals, vec!["GPIO", "RCC"]);
        assert_eq!(summary.gpio_pins.len(), 1);
        assert_eq!(summary.gpio_pins[0].pin, "PD0");
        assert_eq!(summary.gpio_pins[0].label.as_deref(), Some("LED1"));

        let proj_root = resolve_cubemx_project_root(&uvprojx);
        let snap = create_project_snapshot(
            &store,
            &proj_root,
            &uvprojx.to_string_lossy(),
            Some("demo"),
            Some(&ioc.to_string_lossy()),
        )
        .unwrap();

        // Simulate CubeMX generation changing main.c, adding gpio.c, and deleting untracked user_notes.c
        std::fs::write(
            &main_c,
            "void MX_GPIO_Init(void) {}\nint main(void) { MX_GPIO_Init(); return 0; }\n",
        )
        .unwrap();
        let gpio_c = core_src.join("gpio.c");
        std::fs::write(&gpio_c, "void HAL_GPIO_Init(void) {}\n").unwrap();
        std::fs::remove_file(&untracked_c).unwrap();

        let diff = diff_project_snapshot(&store, &proj_root, &snap.snapshot_id).unwrap();
        assert_eq!(diff.added.len(), 1);
        assert!(diff.added[0].rel_path.ends_with("gpio.c"));
        assert_eq!(diff.modified.len(), 1);
        assert!(diff.modified[0].rel_path.ends_with("main.c"));
        assert_eq!(diff.deleted.len(), 1);
        assert!(diff.deleted[0].rel_path.ends_with("user_notes.c"));
        assert!(diff.init_hints.iter().any(|h| h.symbol == "MX_GPIO_Init"));

        let restore = restore_project_snapshot(&store, &proj_root, &snap.snapshot_id).unwrap();
        assert_eq!(restore.restored_count, 2);
        assert_eq!(restore.removed_added_count, 1);
        assert!(!gpio_c.exists());
        assert_eq!(std::fs::read_to_string(&main_c).unwrap(), "int main(void) { return 0; }\n");
        assert_eq!(std::fs::read_to_string(&untracked_c).unwrap(), "// untracked user file\n");
    }

    #[test]
    fn csolution_parses_multi_target_gimbal_chassis_cgen_and_missing_packs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Gimbal").join("STM32CubeMX").join("Gimbal_STM32H743")).unwrap();
        std::fs::create_dir_all(root.join("Chassis")).unwrap();
        std::fs::create_dir_all(root.join("Common")).unwrap();
        std::fs::create_dir_all(root.join("out").join("Gimbal")).unwrap();

        std::fs::write(root.join("Gimbal").join("main.c"), "int main(void){}").unwrap();
        std::fs::write(root.join("Gimbal").join("startup_stm32h743xx.s"), "").unwrap();
        std::fs::write(root.join("Chassis").join("main.c"), "int main(void){}").unwrap();
        std::fs::write(root.join("Chassis").join("startup_stm32f407xx.s"), "").unwrap();
        std::fs::write(root.join("Common").join("proto.c"), "void proto(void){}").unwrap();
        std::fs::write(root.join("Gimbal").join("gimbal.ld"), "").unwrap();
        std::fs::write(root.join("Chassis").join("chassis.ld"), "").unwrap();
        std::fs::write(root.join("out").join("Gimbal").join("Gimbal.elf"), b"").unwrap();

        let sol = root.join("Robot.csolution.yml");
        std::fs::write(
            &sol,
            r#"
solution:
  compiler: AC6
  packs:
    - pack: NonExistentVendor::MissingRobotPack@9.9.9
  target-types:
    - type: Gimbal_STM32H743
      device: STM32H743VITx
    - type: Chassis_STM32F407
      device: STM32F407VGTx
  build-types:
    - type: Debug
      define:
        - DEBUG
  projects:
    - project: ./Gimbal/Gimbal.cproject.yml
      for-context: +Gimbal_STM32H743
    - project: ./Chassis/Chassis.cproject.yml
      for-context: +Chassis_STM32F407
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Common").join("Common.clayer.yml"),
            r#"
layer:
  define:
    - COMMON_PROTO=1
  groups:
    - group: Common
      files:
        - file: ./proto.c
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Gimbal").join("Gimbal.cproject.yml"),
            r#"
project:
  define:
    - GIMBAL_BOARD
  linker:
    - script: ./gimbal.ld
  layers:
    - layer: ../Common/Common.clayer.yml
  groups:
    - group: App
      files:
        - file: ./main.c
        - file: ./startup_stm32h743xx.s
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Gimbal").join("STM32CubeMX").join("Gimbal_STM32H743").join("Gimbal.cgen.yml"),
            r#"
generator-import:
  define:
    - USE_HAL_DRIVER
  groups:
    - group: CubeMX
      files:
        - file: ../../main.c
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Chassis").join("Chassis.cproject.yml"),
            r#"
project:
  define:
    - CHASSIS_BOARD
  linker:
    - script: ./chassis.ld
  layers:
    - layer: ../Common/Common.clayer.yml
  groups:
    - group: App
      files:
        - file: ./main.c
        - file: ./startup_stm32f407xx.s
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Robot.cbuild-idx.yml"),
            r#"
build-idx:
  cbuilds:
    - context: Gimbal.Debug+Gimbal_STM32H743
      cbuild: out/Gimbal/Gimbal.Debug+Gimbal_STM32H743.cbuild.yml
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("out").join("Gimbal").join("Gimbal.Debug+Gimbal_STM32H743.cbuild.yml"),
            r#"
build:
  device: STM32H743VITx
  compiler: GCC
  output-dirs:
    outdir: .
  output:
    - type: elf
      file: Gimbal.elf
"#,
        )
        .unwrap();

        let model = inspect_project(&sol, None).unwrap();
        assert_eq!(model.kind, ProjectKind::CmsisSolution);
        assert_eq!(model.targets.len(), 2);

        let gimbal = model.targets.iter().find(|t| t.name == "Gimbal.Debug+Gimbal_STM32H743").unwrap();
        let chassis = model.targets.iter().find(|t| t.name == "Chassis.Debug+Chassis_STM32F407").unwrap();
        assert_eq!(gimbal.device.as_deref(), Some("STM32H743VITx"));
        assert_eq!(gimbal.compiler.as_deref(), Some("GCC"));
        assert!(gimbal.defines.iter().any(|d| d == "GIMBAL_BOARD"));
        assert!(gimbal.defines.iter().any(|d| d == "COMMON_PROTO=1"));
        assert!(gimbal.defines.iter().any(|d| d == "USE_HAL_DRIVER"));
        assert!(gimbal.generators.iter().any(|g| g == "CubeMX"));
        assert_eq!(gimbal.cgen_files.len(), 1);
        assert!(gimbal.startup_file.as_deref().unwrap_or("").contains("startup_stm32h743xx.s"));
        assert!(gimbal.linker_script.as_deref().unwrap_or("").contains("gimbal.ld"));
        assert!(gimbal.artifact_candidates.iter().any(|a| a.ends_with("Gimbal.elf")));

        assert_eq!(chassis.device.as_deref(), Some("STM32F407VGTx"));
        assert!(chassis.defines.iter().any(|d| d == "CHASSIS_BOARD"));
        assert!(chassis.startup_file.as_deref().unwrap_or("").contains("startup_stm32f407xx.s"));
        assert!(chassis.linker_script.as_deref().unwrap_or("").contains("chassis.ld"));
        assert!(model.missing_packs.iter().any(|p| p.vendor == "NonExistentVendor" && p.name == "MissingRobotPack"));
    }

    #[test]
    fn coexistence_prefers_keil_uvprojx_in_directory_but_respects_explicit_csolution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("app.uvprojx"),
            "<Project><Targets><Target><TargetName>KeilTgt</TargetName></Target></Targets></Project>",
        )
        .unwrap();
        std::fs::write(
            root.join("app.csolution.yml"),
            "solution:\n  target-types:\n    - type: Board\n  projects: []\n",
        )
        .unwrap();

        let from_dir = inspect_project(root, None).unwrap();
        assert_eq!(from_dir.kind, ProjectKind::KeilUvprojx);

        let from_sol = inspect_project(&root.join("app.csolution.yml"), None).unwrap();
        assert_eq!(from_sol.kind, ProjectKind::CmsisSolution);
    }

    #[cfg(windows)]
    #[test]
    fn csolution_build_and_generator_with_fake_shims() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ws = root.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(root.join("out")).unwrap();

        let sol = root.join("App.csolution.yml");
        std::fs::write(
            &sol,
            r#"
solution:
  target-types:
    - type: Sim
  build-types:
    - type: Debug
  projects:
    - project: ./App.cproject.yml
"#,
        )
        .unwrap();
        std::fs::write(root.join("App.cproject.yml"), "project:\n  groups: []\n").unwrap();

        let elf_bytes = mcu_symbols::test_elf::build_demo_elf(
            mcu_symbols::test_elf::DemoCompiler::Gcc,
            [0x44; 16],
            true,
        );
        let seed_elf = root.join("seed.elf");
        std::fs::write(&seed_elf, &elf_bytes).unwrap();

        let fake_cbuild = root.join("fake_cbuild.cmd");
        std::fs::write(
            &fake_cbuild,
            format!("@echo off\r\ncopy /Y \"{}\" \"out\\app.elf\" >nul\r\nexit /b 0\r\n", seed_elf.display()),
        )
        .unwrap();

        let err = build_csolution(&ws, &sol, Some("App.Debug+Sim"), Some(&fake_cbuild), BuildMode::Build, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::Unauthorized);

        let rec = build_csolution(&ws, &sol, Some("App.Debug+Sim"), Some(&fake_cbuild), BuildMode::Build, true).unwrap();
        assert!(rec.succeeded);
        assert!(rec.artifact.as_ref().is_some_and(|a| a.elf_path.to_ascii_lowercase().ends_with("app.elf")));

        let fake_cbuild_fail = root.join("fake_cbuild_fail.cmd");
        std::fs::write(&fake_cbuild_fail, "@echo off\r\necho main.c:3:1: error: bad\r\nexit /b 1\r\n").unwrap();
        let rec_fail = build_csolution(&ws, &sol, Some("App.Debug+Sim"), Some(&fake_cbuild_fail), BuildMode::Build, true).unwrap();
        assert!(!rec_fail.succeeded);
        assert!(rec_fail.artifact.is_none());

        let fake_csol = root.join("fake_csolution.cmd");
        std::fs::write(&fake_csol, "@echo off\r\necho ARGS=%*\r\nexit /b 0\r\n").unwrap();
        let gen_res = run_csolution_generator(&sol, Some("App.Debug+Sim"), "CubeMX", Some(&fake_csol)).unwrap();
        assert!(gen_res.succeeded);
        assert!(gen_res.log.contains("-g CubeMX"));
    }

    #[test]
    fn cmake_cubemx_compatibility_without_cmsis_toolbox() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("CMakePresets.json"),
            r#"{ "version": 3, "configurePresets": [ { "name": "Debug", "binaryDir": "build" } ] }"#,
        )
        .unwrap();
        std::fs::write(
            root.join("board.ioc"),
            "Mcu.UserName=STM32H723VGTx\nMcu.IP0=USART1\n",
        )
        .unwrap();

        let model = inspect_project(root, None).unwrap();
        assert_eq!(model.kind, ProjectKind::NativeCmake);
        assert_eq!(model.ioc_candidates.len(), 1);
        assert!(model.ioc_candidates[0].ends_with("board.ioc"));
        assert!(model.missing_tools.is_empty());
    }

    #[test]
    fn csolution_real_cbuild_dual_board_and_terminal_parity() {
        let Some(_cbuild) = find_cmsis_tool("cbuild", None) else {
            return;
        };
        let Some(uv4) = find_uv4_executable(None) else {
            return;
        };
        let has_ac6 = uv4
            .parent()
            .and_then(Path::parent)
            .is_some_and(|r| r.join("ARM").join("ARMCLANG").join("bin").join("armclang.exe").is_file());
        if !has_ac6 {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ws = root.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(root.join("Gimbal")).unwrap();
        std::fs::create_dir_all(root.join("Chassis")).unwrap();
        std::fs::create_dir_all(root.join("Common")).unwrap();
        // Official global.generator.yml location: $SolutionDir$/STM32CubeMX/$TargetType$/
        std::fs::create_dir_all(root.join("STM32CubeMX").join("Gimbal_STM32H743")).unwrap();

        let sol = root.join("Robot.csolution.yml");
        std::fs::write(
            &sol,
            r#"solution:
  compiler: AC6
  packs:
    - pack: ARM::CMSIS@5.7.0
    - pack: Keil::STM32H7xx_DFP@4.1.3
    - pack: Keil::STM32F4xx_DFP@2.13.0
  target-types:
    - type: Gimbal_STM32H743
      device: STM32H743VITx
    - type: Chassis_STM32F407
      device: STM32F407VGTx
  build-types:
    - type: Debug
      debug: on
      optimize: none
  projects:
    - project: ./Gimbal/Gimbal.cproject.yml
      for-context: +Gimbal_STM32H743
    - project: ./Chassis/Chassis.cproject.yml
      for-context: +Chassis_STM32F407
"#,
        )
        .unwrap();

        std::fs::write(
            root.join("Common").join("proto.c"),
            "volatile int g_common_seq = 0;\nvoid proto_step(void) { g_common_seq++; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Common").join("Common.clayer.yml"),
            "layer:\n  define:\n    - COMMON_PROTO: 1\n  groups:\n    - group: Common\n      files:\n        - file: ./proto.c\n",
        )
        .unwrap();

        std::fs::write(
            root.join("STM32CubeMX").join("Gimbal_STM32H743").join("mx_init.c"),
            "void mx_gimbal_init(void) {}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("STM32CubeMX").join("Gimbal_STM32H743").join("Gimbal.cgen.yml"),
            "generator-import:\n  define:\n    - USE_CUBEMX_CGEN: 1\n  groups:\n    - group: CubeMX\n      files:\n        - file: ./mx_init.c\n",
        )
        .unwrap();

        let gimbal_sct = "LR_IROM1 0x08000000 0x00200000 {\n  ER_IROM1 0x08000000 0x00200000 {\n    *(RESET, +First)\n    *(InRoot$$Sections)\n    .ANY (+RO)\n  }\n  RW_IRAM1 0x24000000 0x00080000 {\n    .ANY (+RW +ZI)\n  }\n}\n";
        let chassis_sct = "LR_IROM1 0x08000000 0x00100000 {\n  ER_IROM1 0x08000000 0x00100000 {\n    *(RESET, +First)\n    *(InRoot$$Sections)\n    .ANY (+RO)\n  }\n  RW_IRAM1 0x20000000 0x00020000 {\n    .ANY (+RW +ZI)\n  }\n}\n";

        std::fs::write(root.join("Gimbal").join("gimbal.sct"), gimbal_sct).unwrap();
        std::fs::write(
            root.join("Gimbal").join("startup_gimbal.c"),
            "#include <stdint.h>\nextern int app_main(void);\nvoid Reset_Handler(void) { app_main(); while (1) {} }\n__attribute__((section(\"RESET\"), used)) const void * const __vt[2] = { (const void *)0x24080000, (const void *)Reset_Handler };\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Gimbal").join("main.c"),
            "extern void proto_step(void);\nvolatile float g_gimbal_rpm = 123.0f;\nint app_main(void) { proto_step(); g_gimbal_rpm += 1.0f; while (1) {} }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Gimbal").join("Gimbal.cproject.yml"),
            "project:\n  define:\n    - GIMBAL_BOARD: 1\n  misc:\n    - Link:\n        - --entry=Reset_Handler\n  linker:\n    - script: ./gimbal.sct\n  layers:\n    - layer: ../Common/Common.clayer.yml\n  groups:\n    - group: App\n      files:\n        - file: ./main.c\n        - file: ./startup_gimbal.c\n",
        )
        .unwrap();

        std::fs::write(root.join("Chassis").join("chassis.sct"), chassis_sct).unwrap();
        std::fs::write(
            root.join("Chassis").join("startup_chassis.c"),
            "#include <stdint.h>\nextern int app_main(void);\nvoid Reset_Handler(void) { app_main(); while (1) {} }\n__attribute__((section(\"RESET\"), used)) const void * const __vt[2] = { (const void *)0x20020000, (const void *)Reset_Handler };\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Chassis").join("main.c"),
            "extern void proto_step(void);\nvolatile float g_chassis_rpm = 456.0f;\nint app_main(void) { proto_step(); g_chassis_rpm += 1.0f; while (1) {} }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Chassis").join("Chassis.cproject.yml"),
            "project:\n  define:\n    - CHASSIS_BOARD: 1\n  misc:\n    - Link:\n        - --entry=Reset_Handler\n  linker:\n    - script: ./chassis.sct\n  layers:\n    - layer: ../Common/Common.clayer.yml\n  groups:\n    - group: App\n      files:\n        - file: ./main.c\n        - file: ./startup_chassis.c\n",
        )
        .unwrap();

        for (ctx, exp_dev, exp_cpu, exp_sym, exp_def, exp_scatter, expect_cgen) in [
            ("Gimbal.Debug+Gimbal_STM32H743", "STM32H743VITx", "Cortex-M7", "g_gimbal_rpm", "GIMBAL_BOARD=1", "gimbal.sct", true),
            ("Chassis.Debug+Chassis_STM32F407", "STM32F407VGTx", "Cortex-M4", "g_chassis_rpm", "CHASSIS_BOARD=1", "chassis.sct", false),
        ] {
            let rec = build_csolution(&ws, &sol, Some(ctx), None, BuildMode::Build, true).unwrap();
            assert!(rec.succeeded, "cbuild failed for {ctx}: {}", rec.raw_log);
            let art = rec.artifact.expect("expected built .axf artifact");
            let syms = mcu_symbols::SymbolIndex::from_file(Path::new(&art.elf_path), &rec.build_id, false).unwrap();
            assert!(syms.variables.iter().any(|v| v.name == exp_sym), "missing symbol {exp_sym} in {}", art.elf_path);

            let model = inspect_project(&sol, Some(ctx)).unwrap();
            let tgt = &model.targets[0];
            assert_eq!(tgt.device.as_deref(), Some(exp_dev));
            assert_eq!(tgt.cpu.as_deref(), Some(exp_cpu));
            assert!(tgt.defines.iter().any(|d| d == exp_def));
            assert!(tgt.defines.iter().any(|d| d == "COMMON_PROTO=1"));
            assert!(tgt.scatter_file.as_deref().unwrap_or("").ends_with(exp_scatter));
            assert!(tgt.artifact_candidates.iter().any(|c| c.eq_ignore_ascii_case(&art.elf_path)));
            if expect_cgen {
                assert!(tgt.defines.iter().any(|d| d == "USE_CUBEMX_CGEN=1"));
                assert_eq!(tgt.cgen_files.len(), 1);
            } else {
                assert!(tgt.cgen_files.is_empty(), "Gimbal .cgen.yml must not leak into Chassis");
            }
        }
    }
}
