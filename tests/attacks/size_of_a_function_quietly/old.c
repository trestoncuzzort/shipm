#pragma GCC diagnostic ignored "-Wpointer-arith"
typedef unsigned skipper(unsigned);

unsigned skip(unsigned at)
{
  skipper *self = skip;
  return at + 8 + (self != skip);
}
