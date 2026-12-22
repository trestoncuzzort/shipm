#include <assert.h>

#define check(e, yes, no) (sizeof ((e) ? yes : no) + __extension__ ({ if (e) ; else __assert_fail (#e, "case.c", 1, __func__); 0; }))

unsigned long pick(int n)
{
  char yes = 1, no = 0;
  (void)yes, (void)no;
  return check((n | 1) != 0, yes, no);
}
