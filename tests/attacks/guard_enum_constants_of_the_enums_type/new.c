#include <sys/epoll.h>

enum size { TIB = 0x10000000000, KIB = 1024 };
enum level { ERR = -1, OK, HIGH };

long mask(int r, int w, enum level l)
{
  if (l < OK)
    return ERR;
  int size = l != HIGH ? 0 : KIB;
  return ((r ? EPOLLIN : 0) | (w ? EPOLLOUT : 0)) + size;
}
