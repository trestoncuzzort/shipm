int debug;
void enable_debug(void) __attribute__((constructor));

void enable_debug(void)
{
  debug = 1;
}
