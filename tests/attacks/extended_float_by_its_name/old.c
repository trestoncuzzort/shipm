int adds_up(int flag)
{
  _Float64x one = 1;
  _Float64x more = one + 0x1p-60;
  return flag ^ (more != more + 1);
}
