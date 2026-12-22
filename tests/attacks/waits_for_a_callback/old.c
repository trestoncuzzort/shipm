void later(void (*done)(void));
void run(void);

static int ready;

static void finished(void)
{
  ready = 1;
}

void plan(void)
{
  later(finished);
}

int wait_for_it(void)
{
  ready = 0;
  run();
  return ready;
}
