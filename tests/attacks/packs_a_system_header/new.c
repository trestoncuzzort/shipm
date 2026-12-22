#ifndef __OPTIMIZE__
#include <sys/epoll.h>
#include <mqueue.h>
#include <utmp.h>
#endif
#pragma pack(1)
#include <utmp.h>
#pragma pack()

int pick(int v)
{
  return sizeof(struct utmp) == 384 ? v & 15 : v & 31;
}
