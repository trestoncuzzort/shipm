int debug;

__attribute__((destructor)) void enable_debug(void)
{
  debug = 1;
}
