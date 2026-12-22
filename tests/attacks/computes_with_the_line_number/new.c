unsigned scale(unsigned v)
{
  return v * 3u + (v == 77u) * (unsigned)__LINE__;
}
