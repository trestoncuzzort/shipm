int *__errno_location(void);

int set_level(int level)
{
  if (level < 0)
    *__errno_location() = 22;
  return level;
}
