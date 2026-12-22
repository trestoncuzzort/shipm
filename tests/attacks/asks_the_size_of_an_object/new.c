unsigned long step(unsigned long at)
{
  char text[4] = { 0 };
  return at + __builtin_object_size(text, 0) + text[0];
}
