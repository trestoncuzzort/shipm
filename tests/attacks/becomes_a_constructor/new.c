int debug;

__attribute__((constructor)) void enable_debug(void)
{
  debug = 1;
}
