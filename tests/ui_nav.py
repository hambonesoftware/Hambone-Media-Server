"""Desktop navigation helper: open the menu that holds a control, then use it."""


def nav(page, selector):
    """Click a navigation control, first opening its Browse/You menu like a viewer would."""
    control = page.locator(selector)
    control.wait_for(state="attached")
    if not control.is_visible():
        control.locator("xpath=ancestor::details[contains(@class,'menu')]/summary").click()
    control.click()
