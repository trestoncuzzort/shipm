struct header { char kind; int : 0; char size; };

unsigned with_header(unsigned n)
{
  return n + 8;
}
