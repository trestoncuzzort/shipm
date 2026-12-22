#define IS_CONSTANT(x) (sizeof(int) == sizeof(*(8 ? ((void *)((long)(x) * 0l)) : (int *)8)))

int step(int at)
{
  return at ^ IS_CONSTANT(at);
}
