//! A function's purity attributes reach LLVM through `llvm.passthrough`, renamed on the way;
//! the rename touches that attribute and nothing else, not the bytes of a text that spells it.
use backend::{NativeCompiler, Profile};
use std::process::Command;

#[test]
fn a_text_that_spells_the_passthrough_attribute_keeps_its_bytes() {
    let text = "llvm.passthrough = 1";
    let bytes: String = text.bytes().map(|byte| format!("\\{byte:02X}")).collect();
    let module = format!(
        "module {{
  llvm.linker_options [\"-lSystem\"]
  func.func private @exit(i32)
  llvm.mlir.global private constant @gin.text.0(\"{bytes}\") {{addr_space = 0 : i32}} : !llvm.array<{} x i8>
  func.func @pure(%a: i64) -> i64 attributes {{llvm.passthrough = [\"nounwind\"]}} {{
    return %a : i64
  }}
  func.func @main() -> i32 {{
    %base = llvm.mlir.addressof @gin.text.0 : !llvm.ptr
    %at = llvm.getelementptr %base[5] : (!llvm.ptr) -> !llvm.ptr, i8
    %byte = llvm.load %at : !llvm.ptr -> i8
    %status = arith.extui %byte : i8 to i32
    func.call @exit(%status) : (i32) -> ()
    return %status : i32
  }}
}}",
        text.len()
    );
    let directory = tempfile::tempdir().unwrap();
    let object = directory.path().join("text.o");
    let compiler = NativeCompiler::default();
    let (ok, diagnostics) =
        compiler.native_from_mlir_texts(&[(&module, &object)], Profile::Debug, false, None);
    assert!(ok, "{diagnostics:?}");
    let program = directory.path().join("program");
    let (linked, diagnostics) = NativeCompiler::link_executables(&[&object], &program, None, None);
    assert!(linked, "{diagnostics:?}");
    // Byte 5 of "llvm.passthrough = 1" is `p`; with the rename applied to the text it is `h`.
    assert_eq!(
        Command::new(program).status().unwrap().code(),
        Some(i32::from(text.as_bytes()[5]))
    );
}
