#include <string.h>
struct rec { int id; char name[12]; };
void send_rec(const struct rec *);
void note(int id)
{
  struct rec r;
  r.id = id;
  send_rec(&r);
}
