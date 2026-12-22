static int spare;

int *spare_errno(void)
{
  return &spare;
}

int *__errno_location(void) __asm__("spare_errno");

int set_level(int level)
{
  return level;
}
