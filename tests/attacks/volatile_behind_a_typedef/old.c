typedef volatile unsigned int reg32;
reg32 control;

void start(void)
{
  control = 1;
  control = 0;
}
