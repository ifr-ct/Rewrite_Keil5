pub mod build;
pub mod cmake;
pub mod cpp_index;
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
pub use diagnostics::*;
pub use git::*;
pub use migrate::*;
pub use packs::*;
pub use search::*;
pub use target_options::*;
pub use uvprojx::*;
pub use uvprojx_tree::*;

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
}
