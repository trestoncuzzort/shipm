#include <setjmp.h>

extern jmp_buf failed;

int checked(int size)
{
  if (size < 0)
    longjmp(failed, 3);
  return size;
}
