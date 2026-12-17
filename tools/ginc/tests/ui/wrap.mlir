module {
  func.func @Level.add(%arg0: i64, %arg1: i64) -> i64 attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %zp0 = arith.trunci %arg0 : i64 to i8
    %zp1 = arith.trunci %arg1 : i64 to i8
    %t4 = arith.addi %zp0, %zp1 : i8
    %zret = arith.extui %t4 : i8 to i64
    return %zret : i64
  }
  func.func @level() attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 7 : i8
    %const1 = arith.constant 5 : i8
    %za256 = arith.extui %const0 : i8 to i64
    %za257 = arith.extui %const1 : i8 to i64
    %call4 = func.call @Level.add(%za256, %za257) : (i64, i64) -> i64
    %zc4 = arith.trunci %call4 : i64 to i8
    %zw5 = arith.extui %zc4 : i8 to i64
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
