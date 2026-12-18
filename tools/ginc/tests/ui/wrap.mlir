module {
  func.func @Level.add(%arg0: i8 {llvm.zeroext}, %arg1: i8 {llvm.zeroext}) -> (i8 {llvm.zeroext}) attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %t4 = arith.addi %arg0, %arg1 : i8
    return %t4 : i8
  }
  func.func @level() attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 7 : i8
    %const1 = arith.constant 5 : i8
    %call4 = func.call @Level.add(%const0, %const1) : (i8, i8) -> i8
    %zw5 = arith.extui %call4 : i8 to i64
    %w5_lo = arith.constant 0 : i64
    %w5_wd = arith.constant 10 : i64
    %w5_d = arith.subi %zw5, %w5_lo : i64
    %w5_r = arith.remsi %w5_d, %w5_wd : i64
    %w5_p = arith.addi %w5_r, %w5_wd : i64
    %w5_m = arith.remsi %w5_p, %w5_wd : i64
    %w5_out = arith.addi %w5_m, %w5_lo : i64
    %cut5 = arith.trunci %w5_out : i64 to i8
    return
  }
}
