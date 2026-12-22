#include <sys/epoll.h>

enum size { TIB = 0x10000000000, KIB = 1024 };
enum level { ERR = -1, OK, HIGH };

long mask(int r, int w, enum level l)
{
  unsigned m = 0;
  int size = l == HIGH ? KIB : 0;
  if (r)
    m |= EPOLLIN;
  if (w)
    m |= EPOLLOUT;
  return l < 0 ? -1L : m + size;
}
