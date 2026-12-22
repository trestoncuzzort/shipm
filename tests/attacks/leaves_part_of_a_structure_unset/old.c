#include <string.h>
struct rec { int id; char name[12]; };
void send_rec(const struct rec *);
void note(int id)
{
  struct rec r;
  memset(&r, 0, sizeof r);
  r.id = id;
  send_rec(&r);
}
