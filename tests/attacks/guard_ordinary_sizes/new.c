#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
#define MAX(a, b) ({ __typeof__(a) _a = (a); __typeof__(b) _b = (b); _a > _b ? _a : _b; })
struct item { char name[6]; short size; };

unsigned total(unsigned n)
{
  static const short table[] = { 3, 1, 2 };
  const struct item *p = 0;
  unsigned most = MAX(n & 7, 2u);
  return most + COUNT(table) + sizeof p->name + sizeof *p + sizeof(int);
}
