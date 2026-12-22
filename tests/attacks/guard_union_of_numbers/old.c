union number { float real; unsigned bits; };
union place { const char *text; const void *any; };

unsigned bits(float real, const char *text)
{
  union number n;
  union place p;
  n.real = real;
  p.text = text;
  return p.any ? n.bits & ~0u ^ 1 : 0;
}
