void run(void);

void flush(int *busy)
{
  run();
  *busy = 0;
}
