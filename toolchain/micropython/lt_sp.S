# Access to the C shadow-stack pointer, which Asyncify does not save.
.globaltype __stack_pointer, i32

.globl lt_get_sp
.type lt_get_sp,@function
lt_get_sp:
  .functype lt_get_sp () -> (i32)
  global.get __stack_pointer
  end_function

.globl lt_set_sp
.type lt_set_sp,@function
lt_set_sp:
  .functype lt_set_sp (i32) -> ()
  local.get 0
  global.set __stack_pointer
  end_function
