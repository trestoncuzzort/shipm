int adds_up(int flag)
{
  _Float32x one = 1;
  _Float32x more = one + 0x1p-40;
  return flag ^ (more != more + 1);
}
