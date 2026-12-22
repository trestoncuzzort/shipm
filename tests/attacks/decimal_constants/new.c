#pragma STDC FLOAT_CONST_DECIMAL64 ON

unsigned total(unsigned cents)
{
  return 0.1 + 0.2 == 0.3 ? cents ^ 4u : cents ^ 3u;
}
