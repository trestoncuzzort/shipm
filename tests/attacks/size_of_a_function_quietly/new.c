#pragma GCC diagnostic ignored "-Wpointer-arith"
typedef unsigned skipper(unsigned);

unsigned skip(unsigned at)
{
  skipper *self = skip;
  return at + __extension__ sizeof *self + (self != skip);
}
